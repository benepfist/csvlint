// Führt Aufträge im Hintergrund aus. Nach dem Laden kommt {type: "ready", fixes}
// oder {type: "unavailable", message}. Je Auftrag eine Nachricht
// {id, action: "inspect" | "check" | "report", file, options, clean};
// Antworten tragen dieselbe id: Ereignisse, dann {type: "done", result} oder
// {type: "failed", message}.
import init, { check, fixes, inspect, report } from "./pkg/csvlint_web.js";

const text = (error) => error?.message ?? String(error);

const ready = init();
ready.then(
  () => self.postMessage({ type: "ready", fixes: fixes() }),
  (error) => self.postMessage({ type: "unavailable", message: text(error) }),
);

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
    send({ type: "failed", message: text(error) });
  }
};
