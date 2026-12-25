// Minimalseite: Datei wählen, Textbericht anzeigen.
const input = document.querySelector("#file");
const status = document.querySelector("#status");
const output = document.querySelector("#report");

let worker;
let job = 0;

function start(file) {
  // Ein laufender Auftrag blockiert den Worker; abbrechen heißt neu starten.
  worker?.terminate();
  worker = new Worker("worker.js", { type: "module" });
  const id = ++job;
  output.textContent = "";
  status.textContent = "wird geladen …";
  worker.onerror = () => {
    if (id === job) status.textContent = "Fehler: Prüfung konnte nicht ausgeführt werden";
  };
  worker.onmessage = async ({ data }) => {
    if (data.id !== job) return;
    if (data.type === "progress") {
      const percent = data.total ? Math.floor((data.bytes / data.total) * 100) : 0;
      status.textContent = `${data.phase}: ${percent} %`;
    } else if (data.type === "failed") {
      status.textContent = `Fehler: ${data.message}`;
    } else if (data.type === "done") {
      const text = await data.result.text();
      if (id !== job) return;
      output.textContent = text;
      status.textContent = "fertig";
    }
  };
  worker.postMessage({ id, action: "report", file, options: {} });
}

input.addEventListener("change", () => {
  if (input.files[0]) start(input.files[0]);
});
