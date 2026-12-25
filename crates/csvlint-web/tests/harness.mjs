// Startet einen lokalen Webserver für target/web und einen Browser ohne Fenster:
// Chrome/Edge über das Chrome DevTools Protocol, Firefox über WebDriver BiDi.
// Auswahl über das erste Argument (chrome, firefox), Pfad über CHROME bzw. FIREFOX.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

export const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const site = join(root, "target", "web");

execFileSync("cargo", ["build", "--quiet", "--locked", "-p", "csvlint-cli"], {
  cwd: root,
  stdio: "inherit",
});
/** Kommandozeile zum Vergleich. */
export const cli = join(
  root, "target", "debug", process.platform === "win32" ? "csvlint.exe" : "csvlint",
);

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
};

/** `files`: zusätzliche Dateien, Pfad → Bytes. */
function serve(files) {
  const server = createServer((req, res) => {
    const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
    const name = path === "/" ? "/index.html" : path;
    const file = join(site, normalize(name));
    const body = files.get(name) ?? (existsSync(file) ? readFileSync(file) : null);
    res.writeHead(body ? 200 : 404, {
      "content-type": TYPES[extname(name)] ?? "application/octet-stream",
    });
    res.end(body ?? "");
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve(server)));
}

async function connect(url, onEvent) {
  const socket = new WebSocket(url);
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = () => reject(new Error("keine Verbindung zum Browser"));
  });
  const pending = new Map();
  let next = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(message.message ?? message.error.message));
      else resolve(message.result);
    } else {
      onEvent(message);
    }
  };
  // sonst wartet ein Test nach einem Absturz des Browsers endlos
  socket.onclose = () => {
    for (const { reject } of pending.values()) reject(new Error("Verbindung zum Browser beendet"));
    pending.clear();
  };
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      if (socket.readyState !== WebSocket.OPEN) {
        reject(new Error("Verbindung zum Browser beendet"));
        return;
      }
      pending.set(++next, { resolve, reject });
      socket.send(JSON.stringify({ id: next, method, params }));
    });
  return { send, close: () => socket.close() };
}

async function waitFor(check, what) {
  for (let i = 0; i < 300; i++) {
    const value = await check();
    if (value) return value;
    await sleep(100);
  }
  throw new Error(`Zeit abgelaufen: ${what}`);
}

/** Inhalt; leer, solange der Browser die Datei noch nicht (fertig) geschrieben hat. */
function read(file) {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return "";
  }
}

const chrome = {
  paths: [
    process.env.CHROME,
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  ],
  args: (profile) => [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--window-size=1200,780",
    "--no-first-run",
    "--disable-extensions",
    ...(process.env.CI ? ["--no-sandbox"] : []),
    "about:blank",
  ],
  async attach(profile, downloads, problems) {
    const portFile = join(profile, "DevToolsActivePort");
    await waitFor(() => read(portFile).includes("\n"), "Browserstart");
    const port = read(portFile).split("\n")[0];
    const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
    const url = targets.find((t) => t.type === "page").webSocketDebuggerUrl;
    const { send, close } = await connect(url, ({ method, params }) => {
      if (method === "Runtime.exceptionThrown") {
        problems.push(params.exceptionDetails.exception?.description);
      } else if (method === "Log.entryAdded" && params.entry.level === "error") {
        problems.push(`${params.entry.text} ${params.entry.url ?? ""}`);
      }
    });
    await send("Runtime.enable");
    await send("Log.enable");
    await send("Page.enable");
    await send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: downloads });
    return {
      close,
      quit: () => send("Browser.close"),
      open: (address) => send("Page.navigate", { url: address }),
      async evaluate(expression) {
        const { result, exceptionDetails: error } = await send("Runtime.evaluate", {
          expression,
          awaitPromise: true,
        });
        if (error) throw new Error(error.exception?.description ?? error.text);
        return result.value;
      },
      async setFiles(selector, files) {
        const { root: doc } = await send("DOM.getDocument");
        const { nodeId } = await send("DOM.querySelector", { nodeId: doc.nodeId, selector });
        await send("DOM.setFileInputFiles", { nodeId, files });
      },
      screenshot: async () => (await send("Page.captureScreenshot")).data,
    };
  },
};

const firefox = {
  paths: [
    process.env.FIREFOX,
    "/usr/bin/firefox",
    "/Applications/Firefox.app/Contents/MacOS/firefox",
    "C:/Program Files/Mozilla Firefox/firefox.exe",
  ],
  args: (profile, downloads) => {
    const prefs = {
      "browser.download.folderList": 2,
      "browser.download.dir": downloads,
      "browser.download.useDownloadDir": true,
      "browser.download.always_ask_before_handling_new_types": false,
    };
    writeFileSync(
      join(profile, "user.js"),
      Object.entries(prefs)
        .map(([key, value]) => `user_pref(${JSON.stringify(key)}, ${JSON.stringify(value)});\n`)
        .join(""),
    );
    return [
      "--headless", "--no-remote", "--remote-debugging-port=0",
      "--width=1200", "--height=780", "--profile", profile, "about:blank",
    ];
  },
  async attach(profile, _downloads, problems) {
    const portFile = join(profile, "WebDriverBiDiServer.json");
    await waitFor(() => read(portFile).trim().endsWith("}"), "Browserstart");
    const { ws_host: host, ws_port: port } = JSON.parse(read(portFile));
    const { send, close } = await connect(`ws://${host}:${port}/session`, ({ method, params }) => {
      if (method === "log.entryAdded" && params.level === "error") problems.push(params.text);
    });
    await send("session.new", { capabilities: {} });
    await send("session.subscribe", { events: ["log.entryAdded"] });
    const { contexts } = await send("browsingContext.getTree");
    const { context } = contexts[0];
    return {
      close,
      quit: () => send("browser.close"),
      open: (url) => send("browsingContext.navigate", { context, url, wait: "complete" }),
      async evaluate(expression) {
        const { type, result, exceptionDetails } = await send("script.evaluate", {
          expression,
          target: { context },
          awaitPromise: true,
        });
        if (type === "exception") throw new Error(exceptionDetails.text);
        return result.value;
      },
      async setFiles(selector, files) {
        const { nodes } = await send("browsingContext.locateNodes", {
          context,
          locator: { type: "css", value: selector },
        });
        await send("input.setFiles", { context, element: { sharedId: nodes[0].sharedId }, files });
      },
      screenshot: async () => (await send("browsingContext.captureScreenshot", { context })).data,
    };
  },
};

/** Öffnet die Seite und ruft `test(page)` auf; räumt danach auf. */
export async function withPage(files, test) {
  if (!existsSync(join(site, "index.html"))) {
    throw new Error("target/web fehlt, zuerst build.mjs ausführen");
  }
  const kind = { chrome, firefox }[process.argv[2] ?? "chrome"];
  const binary = kind?.paths.find((path) => path && existsSync(path));
  if (!binary) throw new Error("Browser nicht gefunden, Pfad über CHROME bzw. FIREFOX angeben");

  const server = await serve(files);
  const profile = mkdtempSync(join(tmpdir(), "csvlint-web-"));
  const downloads = join(profile, "downloads");
  mkdirSync(downloads);
  const browser = spawn(binary, kind.args(profile, downloads), { stdio: "ignore" });
  const exited = new Promise((resolve) => browser.once("exit", resolve));
  const problems = [];
  let driver;
  try {
    driver = await kind.attach(profile, downloads, problems);
    await driver.open(`http://127.0.0.1:${server.address().port}/`);
    const page = {
      problems,
      setFiles: driver.setFiles,
      /** Führt `fn(...args)` in der Seite aus und liefert das Ergebnis. */
      async run(fn, ...args) {
        const call = `(${fn})(...${JSON.stringify(args)})`;
        return JSON.parse(
          await driver.evaluate(`(async () => JSON.stringify((await ${call}) ?? null))()`),
        );
      },
      async until(fn, ...args) {
        try {
          return await waitFor(() => page.run(fn, ...args), String(fn));
        } catch (error) {
          const shown = await page.run(() => document.querySelector("footer").innerText);
          throw new Error(`${error.message}\nStatuszeile: ${shown}`, { cause: error });
        }
      },
      /**
       * Wartet auf eine heruntergeladene Datei und liefert ihren Inhalt. Er kommt
       * aus der Seite, auf der Platte werden Name und Größe geprüft: Nicht überall
       * darf der Test Dateien lesen, die der Browser geschrieben hat.
       */
      async download(name) {
        const base64 = await page.until(async () => {
          const blob = window.savedBlob;
          if (!blob) return null;
          const bytes = new Uint8Array(await blob.arrayBuffer());
          return btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(""));
        });
        await page.run(() => void delete window.savedBlob);
        const content = Buffer.from(base64, "base64");
        // gleichnamige Downloads überschreibt oder nummeriert der Browser: "name(1).csv"
        const matches = (file) => file.replace(/ ?\(\d+\)(?=\.[^.]+$)/, "") === name;
        const sizes = () =>
          readdirSync(downloads).map((file) => [
            file,
            statSync(join(downloads, file), { throwIfNoEntry: false })?.size,
          ]);
        await waitFor(
          () => sizes().some(([file, size]) => matches(file) && size === content.length),
          `Download ${name}`,
        ).catch((error) => {
          const found = JSON.stringify(sizes());
          throw new Error(`${error.message}, ${content.length} Bytes; vorhanden: ${found}`);
        });
        return content;
      },
      /** Bildschirmfoto nach $SCREENSHOTS, falls gesetzt. */
      async screenshot(name) {
        if (!process.env.SCREENSHOTS) return;
        const data = Buffer.from(await driver.screenshot(), "base64");
        writeFileSync(join(process.env.SCREENSHOTS, `${name}.png`), data);
      },
    };
    await page.until(() => location.protocol === "http:" && document.readyState === "complete");
    await page.run(() => {
      const createObjectURL = URL.createObjectURL.bind(URL);
      URL.createObjectURL = (blob) => createObjectURL((window.savedBlob = blob));
    });
    return await test(page);
  } finally {
    // Der Browser beendet sich evtl., bevor er den Befehl beantwortet
    driver?.quit().catch(() => {});
    await Promise.race([exited, sleep(5000, null, { ref: false })]);
    if (browser.exitCode === null) browser.kill();
    driver?.close();
    server.closeAllConnections();
    server.close();
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch {
      // der Browser hält unter Windows evtl. noch Dateien offen
    }
  }
}
