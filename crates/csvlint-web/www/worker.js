// Führt Prüfläufe im Hintergrund aus. Je Auftrag eine Nachricht
// {id, action: "inspect" | "check" | "report", file, options, clean};
// Antworten tragen dieselbe id: Ereignisse, dann {type: "done"} oder {type: "failed"}.
import init, { check, inspect, report } from "./pkg/csvlint_web.js";

const ready = init();
// Ein Ladefehler wird beim ersten Auftrag gemeldet
ready.catch(() => {});

self.onmessage = async ({ data: { id, action, file, options, clean } }) => {
  const send = (message) => self.postMessage({ id, ...message });
  try {
    await ready;
    const run = {
      inspect: () => inspect(file, options, send),
      check: () => check(file, options, Boolean(clean), send),
      report: () => report(file, options, send),
    }[action];
    send({ type: "done", result: run() });
  } catch (error) {
    send({ type: "failed", message: error?.message ?? String(error) });
  }
};
