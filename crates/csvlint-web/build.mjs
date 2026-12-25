// Baut die Webseite nach target/web:  node crates/csvlint-web/build.mjs
// Braucht das Rust-Ziel wasm32-unknown-unknown und wasm-bindgen-cli in der
// Version aus Cargo.lock.
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const crate = dirname(fileURLToPath(import.meta.url));
const root = join(crate, "..", "..");
const target = join(root, "target");
const site = join(target, "web");

const lock = readFileSync(join(root, "Cargo.lock"), "utf8");
const wanted = lock.match(/name = "wasm-bindgen"\r?\nversion = "(.+?)"/)[1];
let installed;
try {
  installed = execFileSync("wasm-bindgen", ["--version"], { encoding: "utf8" }).trim().split(" ")[1];
} catch {
  // nicht installiert
}
if (installed !== wanted) {
  console.error(
    `wasm-bindgen ${wanted} wird gebraucht, gefunden: ${installed ?? "keines"}\n` +
      `  cargo install wasm-bindgen-cli --version ${wanted} --locked`,
  );
  process.exit(1);
}

const run = (cmd, args) => execFileSync(cmd, args, { cwd: root, stdio: "inherit" });
run("cargo", [
  "build", "--locked", "-p", "csvlint-web", "--lib",
  "--target", "wasm32-unknown-unknown", "--profile", "release-web",
  "--target-dir", target,
]);

rmSync(site, { recursive: true, force: true });
mkdirSync(site, { recursive: true });
cpSync(join(crate, "www"), site, { recursive: true });
cpSync(join(root, "assets", "csvlint.svg"), join(site, "csvlint.svg"));
run("wasm-bindgen", [
  "--target", "web", "--no-typescript", "--remove-name-section", "--remove-producers-section",
  "--out-dir", join(site, "pkg"),
  join(target, "wasm32-unknown-unknown", "release-web", "csvlint_web.wasm"),
]);

const wasm = join(site, "pkg", "csvlint_web_bg.wasm");
const kb = (n) => `${Math.round(n / 1024)} KB`;
console.log(`${site}\nWASM: ${kb(statSync(wasm).size)}, gzip ${kb(gzipSync(readFileSync(wasm)).length)}`);
