// Aufträge an den Worker, höchstens einer gleichzeitig.

/** Der Auftrag wurde abgebrochen oder von einem neuen abgelöst. */
export class Cancelled extends Error {}

export class Jobs {
  #worker = null;
  #current = null;
  #lastId = 0;
  #onReady;

  /** `onReady(fixes)`, sobald ein Worker geladen ist. */
  constructor(onReady) {
    this.#onReady = onReady;
    this.#start();
  }

  /** Startet einen Auftrag; ein laufender wird abgebrochen. */
  run(action, { file, options, clean = false, onEvent = () => {} }) {
    this.cancel();
    if (!this.#worker) this.#start();
    return new Promise((resolve, reject) => {
      const id = ++this.#lastId;
      this.#current = { id, resolve, reject, onEvent };
      this.#worker.postMessage({ id, action, file, options, clean });
    });
  }

  /** Ein laufender Auftrag blockiert den Worker; abbrechen heißt neu starten. */
  cancel() {
    if (!this.#current) return;
    this.#stop(new Cancelled());
    this.#start();
  }

  #start() {
    const worker = new Worker("worker.js", { type: "module" });
    this.#worker = worker;
    worker.onmessage = ({ data }) => {
      // Nachrichten eines beendeten Workers können noch unterwegs sein
      if (worker === this.#worker) this.#receive(data);
    };
    worker.onerror = () => {
      if (worker === this.#worker) this.#stop(new Error("Die Prüfung konnte nicht gestartet werden"));
    };
  }

  /** Beendet den Worker; der nächste Auftrag startet einen neuen. */
  #stop(error) {
    this.#worker.terminate();
    this.#worker = null;
    this.#finish("reject", error);
  }

  #receive(data) {
    if (data.type === "ready") {
      this.#onReady(data.fixes);
    } else if (!this.#current || data.id !== this.#current.id) {
      // gehört zu keinem laufenden Auftrag
    } else if (data.type === "done") {
      this.#finish("resolve", data.result);
    } else if (data.type === "failed") {
      // nach einem Programmfehler ist der Zustand des WASM-Moduls unklar
      this.#stop(new Error(data.message));
    } else {
      this.#current.onEvent(data);
    }
  }

  #finish(how, value) {
    const job = this.#current;
    this.#current = null;
    job?.[how](value);
  }
}
