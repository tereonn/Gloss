// Draws the lines of the file: only those in sight, with their colours, the cursor and the marks,
// and what stands between them; and keeps them where the reviewer expects them. A file may have
// tens of thousands of lines.

import type { Ends, Parts, Piece, Place, Row } from "./view.js";

declare global {
  interface HTMLElement {
    /** Is the colours a line is drawn with. */
    coloured?: Piece[];
  }
}

/** Is how the person moved the cursor among the lines; "dialog" when they picked a dialog. */
export type Move = "click" | "read" | "dialog" | "step";

/**
 * Is what stands between the lines: a thread, the input of a dialog, the button by the selection.
 * It stands before the line `before`, below the one above it; 0 is the start of the file.
 */
export interface Insert {
  key: string;
  before: number;
  /** Is what is drawn; the lines put it in its place. */
  element: HTMLElement;
  /** Is the dialog of a thread, and its first line when it has lines. */
  dialog?: number;
  first?: number;
  /** Is whether it lies over the lines and takes no room. */
  float?: boolean;
}

/** Is what is marked on the lines besides the place: the drafts and the lines of the input. */
export interface Layout {
  inserts: Insert[];
  /** Is the lines of the drafts of new dialogs on this file, with their numbers. */
  drafts: [Ends, number][];
  /** Is the lines the input of a new dialog is about. */
  writing: Ends | null;
}

/** Is an insert in its place: how high it is, and its frame on the sheet. */
interface Placed extends Insert {
  height: number;
  frame: HTMLElement;
}

/** Is a side of a diff: after the changes or before them. */
type Side = "+" | "-";

/** Is the height of a line. */
const LINE = 20;

/** Is how many lines are drawn out of sight on each side. */
const SPARE = 30;

/** Is how many lines are in sight around the cursor. */
const AROUND = 3;

/** Is how far from the edges a dialog put in the middle keeps, when it is higher than the room. */
const MARGIN = 24;

/**
 * Is what is shown: the lines as they came, and where the reviewer is among them.
 *
 * It is the sections "lines" and "place" of the picture, kept here as well as among the parts of
 * the page: those are replaced when a picture comes, and this is what was drawn by then, to see
 * what has changed and to leave the lines where they were.
 */
let shown: { version: number | null; file: number | null; view: string | null; rows: Row[] } = {
  version: null,
  file: null,
  view: null,
  rows: [],
};
let place: Omit<Place, "version" | "title"> = {
  views: false,
  cursor: 0,
  selection: null,
  chosen: null,
  marks: [],
  note: null,
};

/** Is the pieces of code of the lines that have colours, by the index of the line. */
let colours = new Map<number, Piece[]>();

/** Is the drawn lines by their index. */
let drawn = new Map<number, HTMLElement>();

/** Is what stands between the lines, in the order it stands there, the note of a tour too. */
let placed: Placed[] = [];

/** Is the drafts and the lines of the input, as they came last. */
let layout: Layout = { inserts: [], drafts: [], writing: null };

/** Is the column: the part that scrolls, and the sheet the lines lie on. */
let scroller: HTMLElement;
let sheet: HTMLElement;

/** Is the note of a tour above its line: its frame, which is kept, and what is in it. */
let note: HTMLElement | null = null;

/** Notes that something between the lines changed its height, say the input grew with a line. */
const grown = new ResizeObserver(() => {
  if (placed.length > 0) relayout();
});

/**
 * Puts into `column` its head and the part that scrolls, where the lines are drawn: anew when it is
 * scrolled or its size changes.
 */
export function begin(column: HTMLElement): void {
  const head = document.createElement("header");
  head.className = "head";
  scroller = document.createElement("div");
  scroller.className = "scroller";
  sheet = document.createElement("div");
  sheet.className = "sheet";
  scroller.append(sheet);
  column.append(head, scroller);

  scroller.addEventListener("scroll", draw);
  scroller.addEventListener("wheel", stopGliding, { passive: true });
  new ResizeObserver(() => {
    relayout();
  }).observe(scroller);
}

/**
 * Takes what came of the lines, `came.lines`, `came.place` and `came.colours`, and what stands
 * between them, `next`, and shows it.
 *
 * `move` is how the person moved the cursor, if they did: "click" on a line, and nothing is
 * scrolled, the line is under the mouse; "step" otherwise. Who came to read, "read" and "dialog",
 * is shown the place once their action is done, by [`showMoved`].
 */
export function showLines(came: Partial<Parts>, move: Move, next: Layout | null): void {
  const before = place;
  const anchor = came.lines && findAnchor(came.lines);
  const other = came.lines && (came.lines.file !== shown.file || came.lines.file === null);
  const stays = came.lines ? null : seenFirst();
  if (came.place) place = came.place;
  if (came.lines) {
    shown = came.lines;
    colours = new Map();
    for (const line of drawn.values()) line.remove();
    drawn = new Map();
  }
  if (next) layout = next;
  if (came.colours?.version === shown.version) {
    for (const [index, pieces] of Object.entries(came.colours.rows)) {
      colours.set(Number(index), pieces);
    }
  }
  const moved = measure(Boolean(came.lines));

  if (came.lines) {
    stopGliding();
    if (other) scroller.scrollLeft = 0;
    if (anchor) scroller.scrollTop = topOf(anchor.index()) - anchor.height;
    else showToRead(true);
  } else if (came.place && place.cursor !== before.cursor && move === "step") {
    showCursor(false);
  } else if (moved && stays) {
    keep(stays);
  }
  draw();
}

/** Returns the first line in sight and how far below the top it is now. */
function seenFirst(): { index: number; height: number } {
  const index = lineAt(scroller.scrollTop);
  return { index, height: topOf(index) - scroller.scrollTop };
}

/**
 * Keeps the line `stays` at its height, and the input that is written in from going under the
 * lower edge: what stands between the lines changed its height.
 */
function keep(stays: { index: number; height: number }): void {
  scroller.scrollTop = topOf(stays.index) - stays.height;
  const field = document.getElementById("message");
  if (!(field instanceof HTMLTextAreaElement) || document.activeElement !== field) return;
  const bottom = field.getBoundingClientRect().bottom - scroller.getBoundingClientRect().top;
  if (bottom > scroller.clientHeight) scroller.scrollTop += bottom - scroller.clientHeight + 8;
}

/** Measures what stands between the lines again, and keeps what is in sight where it was. */
function relayout(): void {
  const stays = seenFirst();
  if (measure(false)) keep(stays);
  draw();
}

/**
 * Shows the place to who came to read it, once their action is done: the cursor, as
 * [`showToRead`] does; for "dialog", the dialog `dialog` in the middle, with its thread, when it
 * has one here. `field` is whether that opened the input of a reply.
 */
export function showMoved(move: Move, dialog: number | null, field: boolean): void {
  if (move === "dialog" && dialog !== null && centreDialog(dialog, field)) return;
  if (move === "read") showToRead(false);
  else if (move === "dialog") showCursor(false);
}

/**
 * Puts the dialog `dialog` in the middle of what is in sight: from its first line, or the top of
 * its thread, to the bottom of the thread. Returns false when it has no thread here.
 */
function centreDialog(dialog: number, field: boolean): boolean {
  const thread = placed.find((one) => one.dialog === dialog);
  if (!thread) return false;
  const start = topOfInsert(thread);
  const top = thread.first === undefined ? start : topOf(thread.first);
  const bottom = start + thread.height;
  const room = scroller.clientHeight;
  let to = (top + bottom) / 2 - room / 2;
  if (bottom - top > room - 2 * MARGIN) to = field ? bottom - room + MARGIN : top - MARGIN;
  glideTo(Math.max(0, to));
  return true;
}

/** Is how long the lines glide to a dialog, in ms. */
const GLIDE = 250;

/** Is the number of the glide that goes on; another number stops it. */
let glide = 0;

/** Is whether the lines glide now. */
let gliding = false;

/** Is what waits for the lines to stand still; null when nothing does. */
let whenStill: (() => void) | null = null;

/**
 * Scrolls the lines smoothly to `top`, at once for who asked for less motion. The page does it and
 * not the browser: WebKit goes on with its own smooth scrolling when the lines are scrolled at once
 * to another place, and takes them away from there.
 */
function glideTo(top: number): void {
  glide += 1;
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
    scroller.scrollTop = top;
    standStill();
    return;
  }
  const number = glide;
  const from = scroller.scrollTop;
  const start = performance.now();
  gliding = true;
  // By a timer and not by frames: a window that is not seen gets no frames, and the lines would
  // stay where they were.
  const step = () => {
    if (number !== glide) return;
    const part = Math.min(1, (performance.now() - start) / GLIDE);
    scroller.scrollTop = from + (top - from) * (1 - (1 - part) ** 3);
    if (part < 1) setTimeout(step, 16);
    else standStill();
  };
  step();
}

/**
 * Stops the glide to a dialog, if it goes on: the lines are scrolled elsewhere, or the mouse is
 * pressed on them and would select other lines than those under it.
 */
export function stopGliding(): void {
  glide += 1;
  standStill();
}

/** Notes that the lines stand still, and does what waited for it. */
function standStill(): void {
  gliding = false;
  const then = whenStill;
  whenStill = null;
  then?.();
}

/**
 * Does `then` once the lines stand still: at once, or when the glide ends or stops. Only the last
 * one given waits.
 */
export function afterGlide(then: () => void): void {
  if (gliding) whenStill = then;
  else then();
}

/** Scrolls as little as it takes to show the input of a dialog, if it is among the lines. */
export function showField(): void {
  const field = document.getElementById("message");
  if (!(field instanceof HTMLTextAreaElement) || !scroller.contains(field)) return;
  const seen = scroller.getBoundingClientRect();
  const { top, bottom } =
    field.closest(".compose")?.getBoundingClientRect() ?? field.getBoundingClientRect();
  if (bottom > seen.bottom)
    scroller.scrollTop += Math.min(bottom - seen.bottom + 8, top - seen.top);
  else if (top < seen.top) scroller.scrollTop -= seen.top - top + 8;
}

/**
 * Shows the line under the cursor to who came to read it and what is below: at a third of the
 * height when the lines are `anew`, or when it is out of sight or near an edge.
 */
export function showToRead(anew: boolean): void {
  stopGliding();
  const below = topOf(place.cursor) - scroller.scrollTop;
  const around = AROUND * LINE;
  if (anew || below < around || below + LINE + around > scroller.clientHeight) {
    scroller.scrollTop = topOf(place.cursor) - scroller.clientHeight / 3;
  }
  // The note of a tour above it may take more than is left there.
  showCursor(true);
}

/**
 * Scrolls as little as it takes to show the line under the cursor with a few around it. `withNote`
 * is whether to show the note of a tour above it too: all of it, or its end when it is too high.
 */
function showCursor(withNote: boolean): void {
  const line = topOf(place.cursor);
  const height = scroller.clientHeight;
  let top = line - AROUND * LINE;
  let under = line + (AROUND + 1) * LINE - height;
  const noteHeight = placed.find((one) => one.key === "note")?.height ?? 0;
  if (withNote && place.note?.line === place.cursor) {
    const fits = noteHeight + LINE <= height;
    top = fits ? Math.min(top, line - noteHeight) : under;
    under = Math.min(under, top);
  }
  if (top < scroller.scrollTop) scroller.scrollTop = Math.max(0, top);
  else if (under > scroller.scrollTop) scroller.scrollTop = under;
  // The browser tells of the scrolling later.
  draw();
}

/**
 * Returns what stays at its height when the same file comes in the other view, `next`: where it
 * is in the new lines, and how far below the top of the column it is now. It is the cursor when it
 * is in sight, otherwise the first line in sight that has a number.
 */
function findAnchor(next: Parts["lines"]): { index: () => number; height: number } | null {
  if (next.file === null || next.file !== shown.file || next.view === shown.view) return null;
  const height = (index: number) => topOf(index) - scroller.scrollTop;

  const cursor = height(place.cursor);
  if (cursor >= 0 && cursor + LINE <= scroller.clientHeight) {
    // Rust has put it already: the head of a hunk has no number to look for.
    return { index: () => place.cursor, height: cursor };
  }

  let index = lineAt(scroller.scrollTop);
  while (index < shown.rows.length && numberOf(shown.rows[index]) === null) index += 1;
  const numbered = numberOf(shown.rows[index]);
  if (!numbered) return null;
  const [side, number] = numbered;

  return {
    height: height(index),
    index: () => {
      let last = 0;
      for (const [index, row] of next.rows.entries()) {
        const there = numberOf(row, side);
        if (there === null) continue;
        last = index;
        if (there[1] >= number) return index;
      }
      return last;
    },
  };
}

/**
 * Returns the side and the number of a line: the number after the changes, of a removed one that
 * before them. With `side` the number on that side; null when there is none, or no line.
 */
export function numberOf(row: Row | undefined, side?: Side): [Side, number] | null {
  if (!row) return null;
  const [kind, first, second] = row;
  if (kind === "@" || kind === "n") return null;
  if (side === undefined) return kind === " " ? ["+", second] : [kind, first];
  if (kind === " ") return [side, side === "+" ? second : first];
  return kind === side ? [side, first] : null;
}

// ---- Where the lines are ----

/** Returns how far from the top of the sheet the line `index` is: below what stands above it. */
function topOf(index: number): number {
  let top = index * LINE;
  for (const one of placed) {
    if (one.before > index) break;
    top += one.height;
  }
  return top;
}

/** Returns how far from the top of the sheet `insert` is. */
function topOfInsert(insert: Placed): number {
  let top = insert.before * LINE;
  for (const one of placed) {
    if (one === insert) break;
    top += one.height;
  }
  return top;
}

/**
 * Returns the line at `top` of the sheet, the nearest one when there is none; what stands between
 * the lines gives the line above it.
 */
function lineAt(top: number): number {
  let above = 0;
  let index: number | null = null;
  for (const one of placed) {
    const start = one.before * LINE + above;
    if (top < start) break;
    if (top < start + one.height) {
      index = one.before - 1;
      break;
    }
    above += one.height;
  }
  index ??= Math.floor((top - above) / LINE);
  return Math.min(Math.max(index, 0), Math.max(0, shown.rows.length - 1));
}

/** Returns the line in sight nearest to `y` of the window; null when there are no lines. */
export function lineNear(y: number): number | null {
  if (shown.rows.length === 0) return null;
  const seen = scroller.getBoundingClientRect();
  const inside = Math.min(Math.max(y - seen.top, 0), scroller.clientHeight - 1);
  return lineAt(scroller.scrollTop + inside);
}

/** Returns on which side of the lines `y` of the window is: -1 above, 1 below, 0 beside them. */
export function sideOf(y: number): number {
  const top = scroller.getBoundingClientRect().top;
  if (y < top) return -1;
  return y > top + scroller.clientHeight ? 1 : 0;
}

/** Scrolls by one line, up when `by` is -1. */
export function scrollLine(by: number): void {
  scroller.scrollTop += by * LINE;
  draw();
}

/** Returns the version of the shown lines. */
export function version(): number | null {
  return shown.version;
}

// ---- Drawing ----

/** Returns how many characters wide `text` is: a tab takes four, what is not ASCII two. */
function widthOf(text: string): number {
  const tabs = text.includes("\t") ? text.split("\t").length - 1 : 0;
  const wide = /\P{ASCII}/u.test(text) ? text.replace(/\p{ASCII}/gu, "").length : 0;
  return text.length + 3 * tabs + wide;
}

/** Returns the text of a line. */
function textOf(row: Row): string {
  return row[0] === " " ? row[3] : row[0] === "@" || row[0] === "n" ? row[1] : row[2];
}

/** Returns whether the numbers before the changes say something those after do not. */
function hasOld(rows: readonly Row[]): boolean {
  return rows.some((row) => row[0] === "-" || (row[0] === " " && row[1] !== row[2]));
}

/** Returns how many digits the largest number of a line takes, 2 at least. */
function digitsOf(rows: readonly Row[]): number {
  let most = 0;
  for (const row of rows) {
    if (typeof row[1] === "number") most = Math.max(most, row[1]);
    if (row[0] === " ") most = Math.max(most, row[2]);
  }
  return Math.max(2, String(most).length);
}

/**
 * Makes the sheet as large as the lines take, with what stands between them in its places; what
 * depends on the lines only when they are `anew`. Returns whether something between the lines got
 * another height or place.
 */
function measure(anew: boolean): boolean {
  if (anew) {
    const widest = shown.rows.reduce((most, row) => Math.max(most, widthOf(textOf(row))), 0);
    sheet.style.setProperty("--widest", String(widest));
    sheet.style.setProperty("--digits", String(digitsOf(shown.rows)));
    sheet.dataset.old = String(hasOld(shown.rows));
  }

  const inserts = [...layout.inserts];
  if (place.note) {
    note ??= document.createElement("div");
    note.className = "stop-note";
    if (note.textContent !== place.note.text) note.textContent = place.note.text;
    // Above its line, below a thread of the line before.
    inserts.push({ key: "note", before: place.note.line, element: note });
  }
  const before = placed.map(
    ({ key, before, height }) => `${key} ${String(before)} ${String(height)}`,
  );
  const frames = new Map(placed.map((one) => [one.key, one.frame]));
  const next = inserts
    .map((insert, order) => ({ insert, order }))
    .sort((one, other) => one.insert.before - other.insert.before || one.order - other.order)
    .map(({ insert }): Placed => {
      let frame = frames.get(insert.key);
      if (!frame) {
        frame = document.createElement("div");
        frame.className = insert.float ? "between float" : "between";
        sheet.append(frame);
      }
      frames.delete(insert.key);
      if (insert.element.parentElement !== frame) {
        frame.replaceChildren(insert.element);
        grown.observe(insert.element);
      }
      insert.element.style.width = `${String(scroller.clientWidth)}px`;
      return { ...insert, frame, height: insert.float ? 0 : insert.element.offsetHeight };
    });
  for (const frame of frames.values()) frame.remove();
  placed = next;

  for (const one of placed) {
    const top = one.float ? topOf(one.before - 1) + LINE + 2 : topOfInsert(one);
    one.frame.style.top = `${String(top)}px`;
  }
  sheet.style.height = `${String(topOf(shown.rows.length))}px`;
  const after = placed.map(
    ({ key, before, height }) => `${key} ${String(before)} ${String(height)}`,
  );
  return before.join() !== after.join();
}

/** Draws the lines in sight, and those near; the drawn ones stay the same elements. */
function draw(): void {
  const first = Math.max(0, lineAt(scroller.scrollTop) - SPARE);
  const last = Math.min(
    shown.rows.length - 1,
    lineAt(scroller.scrollTop + scroller.clientHeight) + SPARE,
  );
  for (const [index, line] of drawn) {
    if (index < first || index > last) {
      line.remove();
      drawn.delete(index);
    }
  }

  const marks = new Map<number, string>();
  const drafts = new Map<number, number>();
  const range = (from: number, to: number, each: (index: number) => void) => {
    for (let index = Math.max(from, first); index <= Math.min(to, last); index += 1) each(index);
  };
  for (const [from, to, state] of place.marks) {
    range(from, to, (index) => marks.set(index, state));
  }
  for (const [[from, to], draft] of layout.drafts) {
    range(from, to, (index) => {
      marks.set(index, "draft");
      drafts.set(index, draft);
    });
  }
  const within = (ends: Ends | null, index: number) => ends && index >= ends[0] && index <= ends[1];
  // The lines go in the order of their places, before what stands between them.
  let next = sheet.querySelector(".line");
  for (let index = first; index <= last; index += 1) {
    let line = drawn.get(index);
    if (!line) {
      const row = shown.rows[index];
      // It is there: `last` is a line of them.
      if (!row) break;
      line = makeLine(row, index);
      drawn.set(index, line);
    }
    if (line === next) next = next.nextElementSibling;
    else sheet.insertBefore(line, next ?? sheet.querySelector(".between"));

    line.style.top = `${String(topOf(index))}px`;
    colour(line, index);
    mark(line, "cursor", index === place.cursor ? "" : undefined);
    const selected = within(place.selection, index) || within(layout.writing, index);
    mark(line, "selected", selected ? "" : undefined);
    mark(line, "chosen", within(place.chosen, index) ? "" : undefined);
    mark(line, "mark", marks.get(index));
    mark(line, "draft", drafts.has(index) ? String(drafts.get(index)) : undefined);
  }
}

/** Notes `value` as the data `name` of `line`; nothing of it when it is undefined. */
function mark(line: HTMLElement, name: string, value: string | undefined): void {
  if (line.dataset[name] === value) return;
  // The data of an element is taken away by deleting it from the dataset.
  if (value === undefined) Reflect.deleteProperty(line.dataset, name);
  else line.dataset[name] = value;
}

/** Returns an element of the class `name` with `text` in it. */
function piece(name: string, text: string | number = ""): HTMLElement {
  const made = document.createElement("span");
  made.className = name;
  made.textContent = String(text);
  return made;
}

/** Makes the line `index` out of `row`. */
function makeLine(row: Row, index: number): HTMLElement {
  const [kind] = row;
  const line = document.createElement("div");
  line.className = "line";
  line.dataset.line = String(index);
  line.dataset.kind = kind;

  const gutter = piece("gutter");
  gutter.append(
    piece("bar"),
    piece("old", kind === " " || kind === "-" ? row[1] : ""),
    piece("new", kind === " " ? row[2] : kind === "+" ? row[1] : ""),
    piece("sign", kind === "+" || kind === "-" ? kind : ""),
  );
  const code = piece("code");
  line.append(gutter, code);
  write(code, row);

  return line;
}

/** Colours the line `index` once its colours are known; what is selected in it stays selected. */
function colour(line: HTMLElement, index: number): void {
  const pieces = colours.get(index);
  if (!pieces || line.coloured === pieces) return;
  line.coloured = pieces;

  const code = line.querySelector(".code");
  const selection = getSelection();
  const row = shown.rows[index];
  // They are there: every line has its code and its row, and the page has its selection.
  if (!code || !selection || !row) return;
  const { anchorNode, anchorOffset, focusNode, focusOffset } = selection;
  const anchor = placeIn(code, anchorNode, anchorOffset);
  const focus = placeIn(code, focusNode, focusOffset);
  write(code, row, pieces);
  if (anchor === null && focus === null) return;
  const [base, baseOffset] = anchor === null ? [anchorNode, anchorOffset] : pointAt(code, anchor);
  const [extent, extentOffset] = focus === null ? [focusNode, focusOffset] : pointAt(code, focus);
  // Both are there: one of them is in the line, so the selection has both.
  if (base && extent) selection.setBaseAndExtent(base, baseOffset, extent, extentOffset);
}

/** Returns how far into the text of `code` the `offset` in `node` is; null when it is not there. */
function placeIn(code: Element, node: Node | null, offset: number): number | null {
  if (!node || !code.contains(node)) return null;
  const range = document.createRange();
  range.setStart(code, 0);
  range.setEnd(node, offset);
  return range.toString().length;
}

/** Returns the node of `code` that has the place `at` of its text, and the offset in that node. */
function pointAt(code: Element, at: number): [Node, number] {
  const texts = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  let left = at;
  while (texts.nextNode()) {
    const text = texts.currentNode;
    // It is a text: the walker shows nothing else.
    const length = text instanceof Text ? text.length : 0;
    if (left <= length) return [text, left];
    left -= length;
  }
  return [code, code.childNodes.length];
}

/**
 * Writes the text of `row` into `code`: in `pieces` by kind, and the words that differ stand out,
 * without colours of their own.
 */
function write(code: Element, row: Row, pieces: readonly Piece[] = []): void {
  const text = textOf(row);
  if (text === "") {
    // WebKit leaves an element with nothing in it out of what is copied.
    code.replaceChildren(document.createElement("br"));
    return;
  }

  const words = row[0] === "+" || row[0] === "-" ? (row[3] ?? []) : [];
  const made: (HTMLElement | string)[] = [];
  const add = (from: number, to: number, kind: string, word: boolean) => {
    if (to <= from) return;
    const part = text.slice(from, to);
    if (word || kind) {
      const span = piece(word ? "word" : "", part);
      if (!word) span.dataset.code = kind;
      made.push(span);
    } else {
      made.push(part);
    }
  };
  // The part from `from` to `to` by the kinds of code.
  const addPlain = (from: number, to: number) => {
    let end = 0;
    for (const [kind, length] of pieces) {
      const start = end;
      end += length;
      add(Math.max(start, from), Math.min(end, to), kind, false);
    }
    add(Math.max(end, from), to, "", false);
  };

  let at = 0;
  for (const [from, to] of words) {
    addPlain(at, from);
    add(from, to, "", true);
    at = to;
  }
  addPlain(at, text.length);
  code.replaceChildren(...made);
}
