// Befunde im gepackten Format aus events.rs und die virtualisierte Liste.

export const SEVERITIES = [
  { key: "error", label: "Fehler", plural: "Fehler" },
  { key: "warning", label: "Warnung", plural: "Warnungen" },
  { key: "info", label: "Hinweis", plural: "Hinweise" },
];

/** Alle Befunde eines Laufs. Entpackt wird ein Befund erst beim Anzeigen. */
export class Issues {
  counts = [0, 0, 0];
  #batches = [];
  // je Befund: Nummer des Pakets, Position in data und in text
  #batch = [];
  #data = [];
  #text = [];

  get length() {
    return this.#batch.length;
  }

  /** Nimmt eine "issues"-Nachricht auf. */
  add({ text, data }) {
    const number = this.#batches.push({ text, data }) - 1;
    for (let at = 0, offset = 0; at < data.length; ) {
      this.#batch.push(number);
      this.#data.push(at);
      this.#text.push(offset);
      this.counts[data[at]]++;
      offset += data[at + 2] + data[at + 3];
      at += 5 + 2 * data[at + 4];
    }
  }

  severity(i) {
    return this.#batches[this.#batch[i]].data[this.#data[i]];
  }

  get(i) {
    const { text, data } = this.#batches[this.#batch[i]];
    const at = this.#data[i];
    const start = this.#text[i];
    const [severity, line, messageLength, contentLength, markCount] = data.subarray(at, at + 5);
    const content = start + messageLength;
    const marks = [];
    for (let m = at + 5; m < at + 5 + 2 * markCount; m += 2) marks.push([data[m], data[m + 1]]);
    return {
      severity,
      line,
      message: text.slice(start, content),
      content: text.slice(content, content + contentLength),
      marks,
    };
  }
}

/** Inhalt mit Markierungen; Dateiinhalte werden nur als Text eingesetzt. */
export function contentNodes({ content, marks }, limit = Infinity) {
  const nodes = [];
  let at = 0;
  for (const [start, end] of marks) {
    if (start >= limit) break;
    if (start === end) continue;
    nodes.push(content.slice(at, start));
    const mark = document.createElement("mark");
    mark.textContent = content.slice(start, Math.min(end, limit));
    nodes.push(mark);
    at = Math.min(end, limit);
  }
  nodes.push(content.slice(at, limit));
  if (content.length > limit) nodes.push("…");
  return nodes;
}

const ROW_HEIGHT = 28;
// Browser begrenzen die Höhe von Elementen; darüber wird das Scrollen gestaucht
const MAX_HEIGHT = 8_000_000;
// in der Liste nur der Anfang sehr langer Zeilen
const MAX_CONTENT = 400;

/** Liste, die nur die sichtbaren Zeilen im DOM hält. */
export class IssueList {
  #box;
  #spacer = document.createElement("div");
  #rows = document.createElement("div");
  #issues = new Issues();
  #visible = [];
  #seen = 0;
  #shown = [true, true, true];
  #selected = -1;
  #frame = 0;
  #onSelect;

  /** `onSelect(issue | null)` bei jeder Änderung der Auswahl. */
  constructor(box, onSelect) {
    this.#box = box;
    this.#onSelect = onSelect;
    this.#spacer.className = "spacer";
    this.#spacer.role = "presentation";
    this.#rows.className = "rows";
    this.#rows.role = "presentation";
    this.#spacer.append(this.#rows);
    box.append(this.#spacer);
    box.addEventListener("scroll", () => this.#schedule());
    box.addEventListener("keydown", (event) => this.#key(event));
    this.#rows.addEventListener("click", (event) => {
      const row = event.target.closest(".row");
      if (row) this.select(Number(row.dataset.index));
    });
    new ResizeObserver(() => this.#schedule()).observe(box);
  }

  get visibleCount() {
    return this.#visible.length;
  }

  reset(issues) {
    this.#issues = issues;
    this.#box.scrollTop = 0;
    this.#filter();
  }

  /** Nach neuen Befunden im selben Lauf aufrufen. */
  update() {
    for (; this.#seen < this.#issues.length; this.#seen++) {
      if (this.#shown[this.#issues.severity(this.#seen)]) this.#visible.push(this.#seen);
    }
    this.#schedule();
  }

  show(severity, on) {
    this.#shown[severity] = on;
    this.#filter();
  }

  /** Wählt die `index`-te sichtbare Zeile; -1 hebt die Auswahl auf. */
  select(index) {
    this.#selected = index;
    this.#onSelect(index >= 0 ? this.#issues.get(this.#visible[index]) : null);
    // erst jetzt scrollen: die Detailansicht kann die Liste verkleinert haben
    if (index >= 0) this.#reveal(index);
    this.#schedule();
  }

  #filter() {
    this.#visible = [];
    this.#seen = 0;
    this.select(-1);
    this.update();
  }

  get #view() {
    return this.#box.clientHeight;
  }

  /** Höhe aller Zeilen und Höhe des gescrollten Elements. */
  get #heights() {
    const full = this.#visible.length * ROW_HEIGHT;
    return { full, used: Math.min(full, MAX_HEIGHT) };
  }

  /** Faktor zwischen Scrollposition und Position in der vollen Liste. */
  get #scale() {
    const { full, used } = this.#heights;
    return full > used ? (full - this.#view) / (used - this.#view) : 1;
  }

  #reveal(index) {
    const scale = this.#scale;
    const top = this.#box.scrollTop * scale;
    const wanted = Math.min(index * ROW_HEIGHT, Math.max(top, (index + 1) * ROW_HEIGHT - this.#view));
    if (wanted !== top) this.#box.scrollTop = wanted / scale;
  }

  #key(event) {
    const last = this.#visible.length - 1;
    if (last < 0) return;
    const page = Math.max(1, Math.floor(this.#view / ROW_HEIGHT) - 1);
    const at = this.#selected;
    const target = {
      ArrowDown: at + 1,
      ArrowUp: at < 0 ? last : at - 1,
      PageDown: at + page,
      PageUp: at - page,
      Home: 0,
      End: last,
    }[event.key];
    if (event.key === "Escape") this.select(-1);
    else if (target !== undefined) this.select(Math.min(last, Math.max(0, target)));
    else return;
    event.preventDefault();
  }

  #schedule() {
    this.#frame ||= requestAnimationFrame(() => {
      this.#frame = 0;
      this.#render();
    });
  }

  #render() {
    this.#spacer.style.height = `${this.#heights.used}px`;
    const scrollTop = this.#box.scrollTop;
    const top = scrollTop * this.#scale;
    const first = Math.max(0, Math.floor(top / ROW_HEIGHT) - 3);
    const end = Math.min(this.#visible.length, Math.ceil((top + this.#view) / ROW_HEIGHT) + 3);
    const rows = [];
    for (let i = first; i < end; i++) rows.push(this.#row(i));
    this.#rows.replaceChildren(...rows);
    this.#rows.style.transform = `translateY(${scrollTop - (top - first * ROW_HEIGHT)}px)`;
    if (this.#selected >= first && this.#selected < end) {
      this.#box.setAttribute("aria-activedescendant", `issue-${this.#selected}`);
    } else {
      this.#box.removeAttribute("aria-activedescendant");
    }
  }

  #row(index) {
    const issue = this.#issues.get(this.#visible[index]);
    const { key, label } = SEVERITIES[issue.severity];
    const row = document.createElement("div");
    row.className = `row ${key}`;
    row.id = `issue-${index}`;
    row.role = "option";
    row.dataset.index = index;
    row.ariaSelected = String(index === this.#selected);
    row.ariaPosInSet = String(index + 1);
    row.ariaSetSize = String(this.#visible.length);
    for (const [name, ...content] of [
      ["line", String(issue.line)],
      ["severity", label],
      ["message", issue.message],
      ["content", ...contentNodes(issue, MAX_CONTENT)],
    ]) {
      const cell = document.createElement("span");
      cell.className = name;
      cell.append(...content);
      row.append(cell);
    }
    return row;
  }
}
