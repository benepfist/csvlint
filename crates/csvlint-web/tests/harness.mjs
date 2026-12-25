// Startet einen lokalen Webserver für target/web und einen Browser ohne Fenster,
// gesteuert über das Chrome DevTools Protocol. Browser: CHROME=<Pfad>, sonst
// eine übliche Installation von Chrome, Chromium oder Edge.
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

export const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const site = join(root, "target", "web");

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
};

function findBrowser() {
  const found = [
    process.env.CHROME,
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  ].find((path) => path && existsSync(path));
  if (!found) throw new Error("kein Browser gefunden, Pfad über CHROME angeben");
  return found;
}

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

async function connect(url) {
  const socket = new WebSocket(url);
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = () => reject(new Error("keine Verbindung zum Browser"));
  });
  const pending = new Map();
  const problems = [];
  let next = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result);
    } else if (message.method === "Runtime.exceptionThrown") {
      problems.push(message.params.exceptionDetails.exception?.description);
    } else if (message.method === "Log.entryAdded" && message.params.entry.level === "error") {
      problems.push(`${message.params.entry.text} ${message.params.entry.url ?? ""}`);
    }
  };
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      pending.set(++next, { resolve, reject });
      socket.send(JSON.stringify({ id: next, method, params }));
    });
  return { send, problems, close: () => socket.close() };
}

/** Öffnet die Seite und ruft `test(page)` auf; räumt danach auf. */
export async function withPage(files, test) {
  if (!existsSync(join(site, "index.html"))) {
    throw new Error("target/web fehlt, zuerst build.mjs ausführen");
  }
  const server = await serve(files);
  const profile = mkdtempSync(join(tmpdir(), "csvlint-web-"));
  const browser = spawn(
    findBrowser(),
    [
      "--headless=new",
      "--remote-debugging-port=0",
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--disable-extensions",
      ...(process.env.CI ? ["--no-sandbox"] : []),
      "about:blank",
    ],
    { stdio: "ignore" },
  );
  let page;
  try {
    const portFile = join(profile, "DevToolsActivePort");
    for (let i = 0; !existsSync(portFile) || !readFileSync(portFile, "utf8").includes("\n"); i++) {
      if (i > 200) throw new Error("Browser startet nicht");
      await sleep(100);
    }
    const port = readFileSync(portFile, "utf8").split("\n")[0];
    const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
    page = await connect(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
    await page.send("Runtime.enable");
    await page.send("Log.enable");
    await page.send("Page.enable");
    await page.send("Page.navigate", { url: `http://127.0.0.1:${server.address().port}/` });

    /** Führt `fn(...args)` in der Seite aus und liefert das Ergebnis. */
    page.run = async (fn, ...args) => {
      const { result, exceptionDetails } = await page.send("Runtime.evaluate", {
        expression: `(${fn})(...${JSON.stringify(args)})`,
        awaitPromise: true,
        returnByValue: true,
      });
      if (exceptionDetails) {
        throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
      }
      return result.value;
    };
    page.until = async (fn, ...args) => {
      for (let i = 0; i < 300; i++) {
        const value = await page.run(fn, ...args);
        if (value) return value;
        await sleep(100);
      }
      throw new Error(`Zeit abgelaufen: ${fn}`);
    };
    await page.until(() => location.protocol === "http:" && document.readyState === "complete");
    return await test(page);
  } finally {
    const exited = new Promise((resolve) => browser.once("exit", resolve));
    await page?.send("Browser.close").catch(() => {});
    if (browser.exitCode === null) {
      await Promise.race([exited, sleep(5000)]);
      browser.kill();
    }
    page?.close();
    server.closeAllConnections();
    server.close();
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch {
      // der Browser hält unter Windows evtl. noch Dateien offen
    }
  }
}
