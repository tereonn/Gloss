// The page of gloss: shows the pictures that come from Rust, and sends back what the person does.
//
// What is selected and what can be done is decided in Rust. The page knows only what a picture
// does not have: where things are scrolled, how wide the columns are, the text being written, the
// open menu and the folded threads.

import * as among from "./among.js";
import { part } from "./bits.js";
import * as draw from "./parts.js";
import * as lines from "./lines.js";
import * as manager from "./manager.js";
import * as menus from "./menus.js";
import * as popups from "./popups.js";
import type { Gesture } from "./fill.js";
import type { Action, Ends, Parts, Picture, Sent, View } from "./view.js";

const { invoke, Channel } = window.__TAURI__.core;

/** Is a field the person writes in. */
type Field = HTMLInputElement | HTMLTextAreaElement;

/** Returns the letters of `text`: its code points, the chars of Rust. */
const letters = (text: string): string[] => Array.from(text);

/** Returns whether `node` is a field the person writes in. */
const isField = (node: unknown): node is Field =>
  node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement;

/** Returns the field `id`; null while it is not on the page. */
const fieldOf = (id: string): Field | null => {
  const found = document.getElementById(id);
  return isField(found) ? found : null;
};

const body = document.body;

/** Is the last of each section that came. */
const parts: Partial<Parts> = {};

/** Is the actions that are not sent yet. */
let queue: Action[] = [];

/** Is the sent action the picture of which has not come. */
let waiting: Sent | null = null;

/** Is the number of the last sent action. */
let count = 0;

/** Is whether the input of a dialog came, or came elsewhere, since the last action was sent. */
let fieldCame = false;

/** Is whether the work is over: no picture comes any more. */
let stopped = false;

/** Is what is written in now, whose it is and its number; null when there is nothing. */
let written: { of: "message" | "session"; number: number } | null = null;

/**
 * Is whether the person is at the input of a dialog: the mouse was last pressed in it or in its
 * thread. The keys go to the input then, also when a click on a message took the cursor out of it.
 */
let nearField = false;

// ---- The pictures ----

/** Is how the cursor among the lines is moved by the actions that are not a step of it. */
const MOVED_BY: Partial<Record<string, lines.Move>> = {
  cursor: "click",
  stretch: "click",
  here: "click",
  dialog: "dialog",
  open_dialog: "dialog",
  reply: "dialog",
  edit: "read",
  open_edit: "read",
  tour: "read",
  enter_tour: "read",
  stop: "read",
};

/** Is the actions that open the input of a dialog: once it is there, the cursor goes into it. */
const OPENS_FIELD = new Set([
  "here",
  "reply",
  "open_dialog",
  "draft",
  "edit_message",
  "pick",
  "key",
]);

/** Is the views in which the person does not see what the keys would do. */
const BLIND = new Set<View | undefined>(["looking", "deleting", "shrinking", "leaving"]);

/** Shows `picture`, and sends the next action when it is the one waited for. */
function accept(picture: Picture): void {
  if (picture.stopped) {
    stop();
    return;
  }
  const came = picture.parts;
  const before = parts.app?.view;
  const picked = pickedRight(parts.right);
  const focus = parts.focus;
  const writing = among.writingOf(parts.window);
  Object.assign(parts, came);
  const now = "window" in came ? among.writingOf(came.window) : null;
  // The input of a dialog opened, or came back, or moved: the typing goes there.
  const fresh = now !== null && (now.dialog !== writing?.dialog || now.at !== writing.at);
  if (fresh) fieldCame = true;
  // What was pressed before or during such a view, or before an error, was pressed blindly: after
  // a deletion `d` and `y` in the tree would delete another folder.
  if (came.app && (BLIND.has(before) || BLIND.has(came.app.view) || came.app.error !== null)) {
    queue = [];
  }
  const any = (...names: (keyof Parts)[]) => names.some((name) => name in came);

  // The lines that were being selected are no more.
  if (came.lines && dragged && !dragged.edge) letGo();
  if (any("app", "status")) showLayers();
  if (any("app", "deleting") && !part("wait").hidden) {
    draw.drawWait(parts);
    if (came.app?.view === "closed") showFolder();
  }
  // The project is shown, however it was opened: this is the last one.
  if (came.app && came.app.view !== "closed") localStorage.setItem("folder", came.app.folder);
  if (any("app", "status") && parts.app && parts.app.error !== null) draw.drawError(parts);
  if (any("app", "iterations", "status")) draw.drawTop(parts);
  if (any("iterations")) draw.drawIterations(parts);
  if (any("files")) draw.drawFiles(parts);
  if (any("right", "tabs", "status")) draw.drawRight(parts);
  if (any("focus", "iterations")) showFocus();
  if (any("lines", "place", "files", "edit", "right")) draw.drawLinesHead(parts);
  // A key that picked another row on the right brings the person to read, as a click on it does.
  const pickedByKey =
    waiting?.do === "key" && focus === "right" && came.right && pickedRight(came.right) !== picked;
  const byKey = parts.right?.kind === "dialogs" ? "dialog" : "read";
  const move = pickedByKey ? byKey : ((waiting && MOVED_BY[waiting.do]) ?? "step");
  const between = ["lines", "place", "colours", "threads", "drafts", "window", "status", "right"];
  if (any(...between.filter((name): name is keyof Parts => name in came))) showAmong(came, move);
  if (any("status")) draw.drawStatus(parts);
  if (any("window", "status", "app", "right")) popups.drawPopup(parts);
  if (any("app", "status")) draw.drawSheet(parts);
  if (any("field", "window")) showField();
  if (fresh) focusField();
  if (any("app", "tree", "node", "warning") && !part("manager").hidden) {
    manager.drawManager(parts);
  }

  if (waiting && picture.done === waiting.id) {
    done(waiting, move, fieldCame);
    waiting = null;
    delete body.dataset.busy;
  }
  // What was done is shown once the lines stand where it took them.
  const number = String(picture.done);
  lines.afterGlide(() => {
    body.dataset.done = number;
  });
  send();
}

/**
 * Shows the person what they came to with `action`, which is done now: the place they came to
 * read, `move`; the input of a dialog they opened, `fresh` when it came with this action.
 */
function done(action: Sent, move: lines.Move, fresh: boolean): void {
  const right = parts.right;
  const row =
    right?.kind === "dialogs" && right.selected !== null ? right.rows[right.selected] : null;
  const writing = among.writingOf(parts.window) !== null;
  // Also when what they came to is where the cursor was: the lines may be scrolled away.
  if (move === "read" || move === "dialog") {
    const opened = writing && (action.do === "reply" || action.do === "open_dialog");
    lines.showMoved(move, action.dialog ?? row?.id ?? null, opened);
  }
  if (lineMenu && action.do === "cursor") {
    popups.drawMenu(
      { items: menus.lineItems(parts, lineMenu.copy), ...lineMenu, chosen: -1 },
      parts,
    );
    lineMenu = null;
  }
  const opens = OPENS_FIELD.has(action.do) && (action.do !== "key" || fresh);
  if (opens && focusField() && move !== "dialog") lines.showField();
}

/**
 * Puts the cursor of the page into the input of a dialog, when it is there and can be written in;
 * returns whether it did. An input that opened or came back gets it, whatever opened it.
 */
function focusField(): boolean {
  const field = fieldOf("message");
  const app = parts.app;
  if (!field || field.readOnly || app?.view !== "review" || app.error !== null || isSheet()) {
    return false;
  }
  field.focus();
  nearField = true;
  return true;
}

/** Draws what stands between the lines with the lines: what came of them, and how they moved. */
function showAmong(came: Partial<Parts>, move: lines.Move): void {
  const inserts = among.drawInserts(parts);
  const drafts = (parts.drafts ?? []).flatMap((draft): [Ends, number][] =>
    draft.lines ? [[draft.lines, draft.id]] : [],
  );
  const window = among.writingOf(parts.window);
  const writing = window?.at === "lines" ? window.lines : null;
  among.fitField();
  lines.showLines(came, move, { inserts, drafts, writing });
}

/** Returns what is selected in the right column, compared as its list compares it. */
function pickedRight(right: Parts["right"] | undefined): string | null {
  if (!right) return null;
  const row = right.selected === null ? undefined : right.rows[right.selected];
  return `${right.kind} ${String(right.tour)} ${row ? String(row.id ?? right.selected) : ""}`;
}

/** Returns whether the sheet that asks whether to leave stands over the window. */
function isSheet(): boolean {
  const app = parts.app;
  return Boolean(parts.status?.question?.closing) && app?.error === null && app.view !== "leaving";
}

/**
 * Puts the layers as the sections "app" and "status" say: what is covered keeps its size and
 * takes nothing.
 */
function showLayers(): void {
  if (!parts.app) return;
  const { view, error } = parts.app;
  body.dataset.view = view;
  const covered = part("review").inert;
  const sheet = isSheet();

  part("manager").hidden = !["manager", "deleting", "shrinking"].includes(view);
  if (part("manager").hidden) manager.closeManager();
  part("wait").hidden = view === "review" || view === "manager";
  part("error").hidden = error === null;
  part("error").inert = false;
  part("sheet").inert = error !== null;
  part("wait").inert = error !== null || sheet;
  const under = !part("wait").hidden || error !== null || sheet;
  for (const id of ["top", "status", "manager", "popup", "help"]) part(id).inert = under;
  part("review").inert = !part("manager").hidden || under;

  if (part("review").inert) {
    letGo();
    popups.drawMenu(null, parts);
    // WebKit lets a covered field keep the cursor, and write what is typed into it.
    const active = document.activeElement;
    if (active instanceof HTMLElement && !part("wait").contains(active)) active.blur();
  } else if (covered) {
    // The input of a dialog came back from under the cover.
    if (!focusField()) fieldNow()?.focus();
  }
}

/** Shows which column takes the keys. */
function showFocus(): void {
  for (const column of document.querySelectorAll(".column")) {
    if (!(column instanceof HTMLElement)) continue;
    if (column.dataset.column === parts.focus) column.dataset.active = "";
    else delete column.dataset.active;
  }
}

/** Shows the folder to open: that of the last project shown, or else the one gloss looked in. */
function showFolder(): void {
  const field = fieldOf("project-folder");
  // The waiting has just been drawn with it, by the section "app".
  if (!field || !parts.app) return;
  if (field.value === "") field.value = localStorage.getItem("folder") ?? parts.app.folder;
  field.focus();
}

/**
 * Puts the text of the section "field" into the field, when it is another one: while the number is
 * the same, the text there is newer than the one that came. Returns whether it is another one.
 */
function showField(): boolean {
  const { field } = parts;
  if (!field) {
    // While the page waits for something the person did, that took the field away.
    const asked = waiting !== null && !["text", "name"].includes(waiting.do);
    if (written && !asked) deaf = true;
    written = null;
    return false;
  }
  const input = fieldOf(field.of === "message" ? "message" : "session-name");
  if (written?.of === field.of && written.number === field.number) return false;
  written = { of: field.of, number: field.number };
  // The window is drawn with it before.
  if (!input) return true;
  input.value = field.text;
  if (!input.readOnly) {
    if (fieldNow() === input) input.focus();
    takeTyped(input);
    input.setSelectionRange(input.value.length, input.value.length);
  }
  // Whether there is something to send is drawn by the text.
  if (field.of === "message") showAmong({}, "step");
  return true;
}

/**
 * Takes the letters typed before the field came out of the queue into `input`. Rust would put them
 * in as well, but the next text of the field would be without them.
 */
function takeTyped(input: Field): void {
  const typedKey = ({ do: name, key }: Action) =>
    name === "key" && key !== undefined && (key === "Backspace" || letters(key).length === 1)
      ? key
      : null;
  let typed = 0;
  for (const action of queue) {
    const key = typedKey(action);
    if (key === null) break;
    if (key === "Backspace") input.value = letters(input.value).slice(0, -1).join("");
    else input.value += key;
    typed += 1;
  }
  if (typed > 0) queue.splice(0, typed, textOf(input));
}

/** Shows that there is nobody to talk to, and sends nothing more. */
function stop(): void {
  stopped = true;
  queue = [];
  delete body.dataset.busy;
  letGo();
  for (const id of ["top", "review", "manager", "status", "wait", "popup", "help", "sheet"]) {
    part(id).inert = true;
  }
  part("error").hidden = false;
  draw.drawStopped();
}

// ---- The actions ----

/** Puts `action` into the queue; a newer text or selection takes the place of the last one. */
function push(action: Action): void {
  if (stopped) return;
  const last = queue[queue.length - 1];
  const same =
    ["text", "name", "stretch"].includes(action.do) &&
    last?.do === action.do &&
    last.field === action.field &&
    last.version === action.version;
  if (same) queue[queue.length - 1] = action;
  else queue.push(action);
  send();
}

/** Sends the next action once the picture of the last one is shown. */
function send(): void {
  if (waiting || stopped) return;
  const next = queue.shift();
  if (!next) return;
  count += 1;
  const sent = { id: count, ...next };
  waiting = sent;
  fieldCame = false;
  body.dataset.sent = String(count);
  setTimeout(() => {
    if (waiting === sent && !stopped) body.dataset.busy = "";
  }, 300);
  invoke("act", { action: sent }).catch(stop);
}

/** Returns the action that tells the text of `input`. */
function textOf(input: Field): Action {
  // Something is written in while there is a field.
  return input.id === "message" && written
    ? { do: "text", field: written.number, text: input.value }
    : { do: "name", text: input.value };
}

/** Opens the project in the folder of the field. */
function openFolder(): void {
  const path = fieldOf("project-folder")?.value.trim() ?? "";
  if (path !== "") push({ do: "open", path });
}

// ---- The keys ----

/** Returns the field the typing goes to, wherever the cursor of the page is; null for none. */
function fieldNow(): Field | null {
  if (stopped || !parts.app || parts.app.error !== null || isSheet()) return null;
  if (parts.app.view === "closed") return fieldOf("project-folder");
  if (parts.app.view !== "review" || !written) return null;
  if (written.of === "session") return fieldOf("session-name");
  const field = fieldOf("message");
  if (!field || field.readOnly || popups.isAbove(parts)) return null;
  return document.activeElement === field || nearField ? field : null;
}

/** Returns the name of the key of `event` as Rust knows it; null for one that says nothing. */
function nameOf(event: KeyboardEvent): string | null {
  const arrow = event.key.match(/^Arrow(Up|Down|Left|Right)$/);
  if (arrow) return arrow[1] ?? null;
  // Pressed before the input of a dialog came, it is a new line there, not a message sent.
  if (event.key === "Enter" && event.shiftKey) return "\n";
  if (["Enter", "Escape", "Backspace"].includes(event.key)) return event.key;
  if (event.key === "Tab") return event.shiftKey ? "ShiftTab" : "Tab";
  // A key of one char of Rust, a code point, is a letter.
  if (letters(event.key).length === 1) return event.ctrlKey ? `Ctrl+${event.key}` : event.key;
  return null;
}

/** Is the keys that move: only they go on while they are held, in both layouts. */
const MOVES = new Set(["Up", "Down", "j", "k", "о", "л"]);
for (const key of "duвг") MOVES.add(`Ctrl+${key}`);

/** Is how long the person stops for when a word is over, in ms. */
const PAUSE = 1000;

/** Is when the last key was pressed, by the time of the events. */
let lastKey = 0;

/**
 * Is whether keys do nothing: the field went away by itself, say another window switched the
 * session, and the rest of the word would be taken for keys of the review. It is until a pause
 * between the keys, or until the mouse is pressed.
 */
let deaf = false;

function onKey(event: KeyboardEvent): void {
  if (event.timeStamp - lastKey >= PAUSE) deaf = false;
  lastKey = event.timeStamp;
  if (stopped || !parts.app) return;
  const { view, error } = parts.app;
  const closing = Boolean(parts.status?.question?.closing);
  if (error === null && !["review", "manager", "closed"].includes(view)) return;
  const key = nameOf(event);
  if (event.metaKey || event.altKey || (event.ctrlKey && event.key.toLowerCase() === "c")) {
    const field = fieldNow();
    if (key === "Enter" && event.metaKey && field?.id === "message" && !isComposing(event)) {
      event.preventDefault();
      act({ do: "send" });
    }
    return;
  }
  // Over an error or under the sheet, only the window knows what a key means.
  if (error !== null && !closing) {
    if (key === "Enter") act({ do: "retry" });
    event.preventDefault();
    return;
  }
  if (error !== null || isSheet()) {
    event.preventDefault();
    if (key !== null && !event.repeat) act({ do: "key", key });
    return;
  }
  if (deaf) {
    event.preventDefault();
    return;
  }
  if (isComposing(event) || key === null) return;
  if (onMenuKey(event, key) || onChoice(event)) return;

  let action: Gesture | null;
  const message = fieldOf("message");
  const at = message && (document.activeElement === message || nearField);
  const field = fieldNow();
  if (message && at && popups.isAbove(parts)) {
    // The popup by a button on top hears it first; what is written stays.
    action = { do: "key", key, beside: false };
  } else if (field) {
    if (event.ctrlKey) return;
    if (document.activeElement !== field) field.focus();
    action = inField(field, key);
    if (!action) return;
  } else {
    action = message ? { do: "key", key, beside: !at } : { do: "key", key };
  }

  event.preventDefault();
  if (event.repeat && (!MOVES.has(key) || queue.length > 0 || waiting)) return;
  act(action);
}

/** Returns whether an input method is putting the text together: the keys are its own then. */
function isComposing(event: KeyboardEvent): boolean {
  // The Enter that takes what an input method offers is not a message sent: Safari gives it
  // without isComposing, but with this code, and nothing newer tells it.
  // eslint-disable-next-line @typescript-eslint/no-deprecated
  return event.isComposing || event.keyCode === 229;
}

/** Does `key` in the open menu; returns whether there is one. Another key closes it. */
function onMenuKey(event: KeyboardEvent, key: string): boolean {
  const menu = popups.openMenu();
  if (!menu) return false;
  if (key === "Up" || key === "Down") popups.stepMenu(key === "Up" ? -1 : 1, parts);
  else if (key === "Enter") choose(menu.chosen);
  else if (key === "Escape") popups.drawMenu(null, parts);
  else {
    popups.drawMenu(null, parts);
    return false;
  }
  event.preventDefault();
  return true;
}

/** Chooses an answer to the agent by its number; returns whether it did. */
function onChoice(event: KeyboardEvent): boolean {
  const window = parts.window;
  if (window?.kind !== "permission" || !/^[1-9]$/.test(event.key)) return false;
  event.preventDefault();
  const choice = Number(event.key) - 1;
  if (choice < window.choices.length) act({ do: "choose", choice });
  return true;
}

/** Returns what `key` means in `field`; null when it is the browser's to write it. */
function inField(field: Field, key: string): Gesture | null {
  if (field.id === "project-folder") return key === "Enter" ? { do: "open" } : null;
  if (key === "Escape") return { do: "key", key, beside: false };
  if (field.id === "session-name") {
    if (key === "Enter") return { do: "create" };
    // There is nowhere else to go from the field.
    return key === "Tab" || key === "ShiftTab" || key === "\n" ? {} : null;
  }
  const window = among.writingOf(parts.window);
  const reply = window !== null && window.dialog !== null && !window.editing;
  if (key === "Up" && reply && field.value === "") return { do: "pick", earlier: true };
  if (key === "Tab" || key === "ShiftTab") return { do: "pick", earlier: key === "Tab" };
  return null;
}

/** Is whether the page itself undoes and redoes: the text comes back as it was, nothing is sent. */
let redoing = false;

function onInput({ target }: Event): void {
  if (redoing || !isField(target) || target.id === "project-folder" || !written) return;
  push(textOf(target));
  if (target.id === "message") showAmong({}, "step");
}

/** Pastes into the field what is pasted past it. */
function onPaste(event: Event): void {
  const message = fieldOf("message");
  if (message && event.target === message && popups.isAbove(parts)) {
    event.preventDefault();
    return;
  }
  // Where the typing goes: after a click on the code it goes past the field, and so does this.
  const field = fieldNow();
  if (!field || field.readOnly || event.target === field) return;
  // Without it the item of the menu is grey while the cursor is not in a field.
  event.preventDefault();
  if (event.type === "beforepaste") return;
  // A paste has what is pasted.
  if (!(event instanceof ClipboardEvent) || !event.clipboardData) return;
  field.focus();
  nearField = true;
  closeTyping(field);
  // It is the one way to write into a field as typing does, so that it can be undone.
  // eslint-disable-next-line @typescript-eslint/no-deprecated
  document.execCommand("insertText", false, event.clipboardData.getData("text/plain"));
}

/**
 * Ends the typing in `field`, so that what is written next is undone apart from it. WebKit puts
 * every insertText into the typing still open, also after the cursor moved; an undo with its redo
 * closes it, and leaves the text and the cursor as they were.
 */
function closeTyping(field: Field): void {
  const { selectionStart, selectionEnd } = field;
  redoing = true;
  /* eslint-disable @typescript-eslint/no-deprecated -- the one way to reach the undo of a field */
  document.execCommand("undo");
  document.execCommand("redo");
  /* eslint-enable @typescript-eslint/no-deprecated */
  redoing = false;
  field.setSelectionRange(selectionStart, selectionEnd);
}

// ---- The mouse ----

/** Is what a double click does: an action, or something done on the page itself. */
type Double = Gesture | (() => void) | undefined;

/** Is where the button was pressed last. */
let pressed: { actor: HTMLElement | null; code: boolean; x: number; y: number } | null = null;

/** Is what the last single click was on, and what a double click would do; null when on nothing. */
let first: { actor: HTMLElement; does: string | undefined; double: Double } | null = null;

/** Is what is being dragged: an edge of a column, or the end of a selection of lines. */
let dragged:
  | { edge: Edge; timer?: undefined; moved?: undefined }
  | {
      edge?: undefined;
      from: number;
      to: number;
      version: number | null;
      y: number;
      timer?: ReturnType<typeof setInterval>;
      moved?: boolean;
    }
  | null = null;

/** Is whether the click that ends a drag is still to come. */
let draggedClick = false;

/** Returns the innermost element around `target` that a click does something to. */
function actorOf(target: EventTarget | null): HTMLElement | null {
  let node =
    target instanceof HTMLElement ? target : target instanceof Node ? target.parentElement : null;
  while (node && !node.acts?.click && !node.matches(".line, .edge")) node = node.parentElement;
  return node;
}

/** Returns the line of the file around `target` and whether it is its numbers; null for none. */
function lineOf(target: EventTarget | null): { index: number; number: boolean } | null {
  if (!(target instanceof Element)) return null;
  const line = target.closest("#lines .line");
  if (!(line instanceof HTMLElement)) return null;
  // The bar of a dialog is beside the numbers, and is not one of them.
  const number = target.closest(".gutter") !== null && target.closest(".bar") === null;
  return { index: Number(line.dataset.line), number };
}

/** Returns whether `target` is the code of a line of the file. */
function isCode(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest("#lines .code") !== null;
}

/** Returns what a click and a double click on `actor` do; `shift` is whether Shift is held. */
function gestureOn(
  actor: HTMLElement,
  target: EventTarget | null,
  shift: boolean,
): { click?: Gesture | undefined; double?: Double } {
  const edge = actor.dataset.edge;
  if (actor.matches(".edge") && isEdge(edge)) {
    return {
      double: () => {
        resetEdge(edge);
      },
    };
  }

  const line = actor.matches(".line") && lineOf(target);
  if (line) {
    const draft = actor.dataset.draft;
    if (draft && target instanceof Element && target.closest(".bar")) {
      return { click: { do: "draft", draft: Number(draft) } };
    }
    const place = { version: lines.version(), line: line.index };
    if (shift && parts.place?.views) return { click: { do: "stretch", ...place } };
    if (!line.number) return { click: { do: "cursor", ...place } };
    const one = () => {
      selectLine(line.index);
    };
    return { click: { do: "cursor", ...place }, double: parts.place?.views ? one : undefined };
  }

  const { click, shift: shifted, double } = actor.acts ?? {};
  return { click: shift && shifted ? shifted : click, double };
}

/** Returns the box of the popup by a button on top, when one is open; null otherwise. */
function popupBox(): Element | null {
  const root = part("popup");
  return root.hidden || popups.openMenu() ? null : root.firstElementChild;
}

function onClick(event: MouseEvent): void {
  const actor = actorOf(event.target);
  const press = pressed;
  pressed = null;
  // Whatever becomes of this click, a double one does nothing of the one before it.
  const single = event.detail <= 1;
  if (single) first = null;
  if (draggedClick) {
    draggedClick = false;
    return;
  }
  const box = popupBox();
  // The buttons above and below the columns work over it: Rust closes it when theirs opens. Over
  // the help they only close it.
  const target = event.target instanceof Element ? event.target : null;
  const bar = target !== null && target.closest("#top button, #status button") !== null;
  if (bar && parts.window?.kind === "help") {
    if (single) act({ do: "close_help" });
    return;
  }
  if (box && target && !box.contains(target) && !bar) {
    if (single) act(part("popup").acts?.click);
    return;
  }
  if (!actor) return;
  if (event.detail > 0 && press) {
    // Pressed on one thing and let go on another: text was being selected, say.
    if (press.actor !== actor) return;
    const far = Math.hypot(event.clientX - press.x, event.clientY - press.y) > 3;
    if (press.code && (far || !isCode(event.target) || hasSelection())) return;
  }

  const does = actor.acts?.click?.does;
  if (single) {
    const gesture = gestureOn(actor, event.target, event.shiftKey);
    first = { actor, does, double: gesture.double };
    if (actor.matches(".line") && lineOf(event.target)?.number && !event.shiftKey) {
      selectLine(Number(actor.dataset.line));
      return;
    }
    act(gesture.click, actor);
  } else if (first?.actor === actor && first.does === does) {
    act(gestureOn(actor, event.target, event.shiftKey).click, actor);
  }
}

/**
 * Selects the line `index`, as a click on its number does: the cursor on it, and the selection of
 * it alone where lines can be selected.
 */
function selectLine(index: number): void {
  const place = { version: lines.version(), line: index };
  act({ do: "cursor", ...place });
  if (parts.place?.views) act({ do: "stretch", ...place });
}

/** Returns whether text is selected with the mouse. */
function hasSelection(): boolean {
  const selection = getSelection();
  return selection !== null && !selection.isCollapsed;
}

function onDoubleClick(): void {
  // What it was on is kept: a third quick click on a check is one more click on it.
  const double = first?.double;
  if (typeof double === "function") double();
  else act(double);
}

/** Puts `action` of a gesture on `actor` into the queue, or does it when it is the page's own. */
function act(action: Gesture | null | undefined, actor?: HTMLElement): void {
  if (!action?.do) return;
  if (action.do === "open") openFolder();
  else if (action.do === "item") choose(action.choice ?? -1);
  else if (action.do === "menu" && actor) openMenuOf(actor, action);
  else if (action.do === "fold") {
    if (action.dialog !== undefined) among.fold(action.dialog);
    showAmong({}, "step");
  } else push(action);
}

/** Does the item `index` of the open menu, and closes it. */
function choose(index: number): void {
  const item = popups.openMenu()?.items[index];
  popups.drawMenu(null, parts);
  if (!item || item.off) return;
  // It is the one way to copy what is selected without asking for the clipboard.
  // eslint-disable-next-line @typescript-eslint/no-deprecated
  if (item.selection) document.execCommand("copy");
  else if (item.copy !== undefined) copyText(item.copy);
  for (const action of item.actions ?? []) push(action);
}

/** Puts `text` on the clipboard, through a field nobody sees. */
function copyText(text: string): void {
  const field = document.createElement("textarea");
  field.value = text;
  field.className = "unseen";
  document.body.append(field);
  field.select();
  // It is the one way to copy without asking for the clipboard.
  // eslint-disable-next-line @typescript-eslint/no-deprecated
  document.execCommand("copy");
  field.remove();
}

/** Opens the menu of the button `actor`, under it. */
function openMenuOf(actor: HTMLElement, action: Action): void {
  const items = menus.menuOf(action, parts);
  const place = actor.getBoundingClientRect();
  popups.drawMenu({ items, x: place.left, y: place.bottom + 4, chosen: -1 }, parts);
}

/**
 * Is the menu of a line that waits for the cursor to come to that line: what it says is about the
 * lines then. Null when none waits.
 */
let lineMenu: { x: number; y: number; copy: boolean } | null = null;

/** Opens the menu of what is under the mouse, in place of that of the system when it has one. */
function onMenu(event: MouseEvent): void {
  const actor = actorOf(event.target);
  const managing = part("manager");
  const live = !part("review").inert || (!managing.hidden && !managing.inert);
  if (!live) return;
  const at = { x: event.clientX, y: event.clientY, chosen: -1 };
  const line = actor?.matches(".line") ? Number(actor.dataset.line) : null;
  // Where the lines are, also without them, but not on what stands between them.
  const target = event.target instanceof Element ? event.target : null;
  const inLines = target?.closest("#lines .scroller") && !target.closest(".insert");
  if (line !== null || inLines) {
    event.preventDefault();
    const [from, to] = parts.place?.selection ?? [-1, -1];
    const copy = isCode(event.target) && hasSelection();
    if (line === null || (line >= from && line <= to)) {
      popups.drawMenu({ items: menus.lineItems(parts, copy), ...at }, parts);
    } else {
      // Out of the selection the line gets the cursor first; the menu is about it then.
      lineMenu = { x: at.x, y: at.y, copy };
      push({ do: "cursor", version: lines.version(), line });
    }
    return;
  }
  const items = actor ? menus.itemsOf(actor, parts) : [];
  if (items.length === 0) return;
  event.preventDefault();
  popups.drawMenu({ items, ...at }, parts);
}

function onPress(event: PointerEvent): void {
  const actor = actorOf(event.target);
  pressed = { actor, code: isCode(event.target), x: event.clientX, y: event.clientY };
  draggedClick = false;
  deaf = false;
  const target = event.target instanceof Element ? event.target : null;
  if (popups.openMenu() && !target?.closest("#popup")) popups.drawMenu(null, parts);
  const field = fieldOf("message");
  const place = field?.closest(".thread") ?? field?.closest(".compose");
  if (!target?.closest("#popup, #help, #top"))
    nearField = Boolean(target && place?.contains(target));
  // With Ctrl it opens the menu of the system, and nobody tells that the button was let go.
  if (event.button !== 0 || event.ctrlKey || !actor) return;

  const edge = actor.dataset.edge;
  if (actor.matches(".edge") && isEdge(edge)) {
    dragged = { edge };
    body.dataset.dragged = edge;
  }
  const line = actor.matches(".line") && lineOf(event.target);
  if (line) lines.stopGliding();
  if (line && line.number && !event.shiftKey && parts.place?.views) {
    dragged = { from: line.index, to: line.index, version: lines.version(), y: event.clientY };
  }
}

/** Keeps the keys with the page: a button that took the cursor would take them too. */
function keepFocus(event: Event): void {
  if (event.target instanceof Element && event.target.closest("button, #popup")) {
    event.preventDefault();
  }
}

function onMove(event: PointerEvent): void {
  // The button was let go where the page was not told.
  if (event.buttons === 0) letGo();
  if (!dragged) return;
  if (dragged.edge) {
    moveEdge(dragged.edge, event.clientX, event.clientY);
    return;
  }
  dragged.y = event.clientY;
  dragged.timer ??= setInterval(scrollAfter, 50);
  stretchTo(lines.lineNear(event.clientY));
}

/** Takes the selection of lines that is being dragged to the line `index`. */
function stretchTo(index: number | null): void {
  // It is called while lines are dragged.
  if (!dragged || dragged.edge) return;
  if (index === null || index === dragged.to) return;
  const { from, version } = dragged;
  if (!dragged.moved) push({ do: "cursor", version, line: from });
  dragged.moved = true;
  dragged.to = index;
  push({ do: "stretch", version, line: index });
}

/** Scrolls the lines while the mouse is held above or below them. */
function scrollAfter(): void {
  // It is called while lines are dragged.
  if (!dragged || dragged.edge) return;
  const side = lines.sideOf(dragged.y);
  if (side === 0) return;
  lines.scrollLine(side);
  stretchTo(lines.lineNear(dragged.y));
}

/** Ends the drag, as if the button was let go. */
function letGo(): void {
  if (!dragged) return;
  clearInterval(dragged.timer);
  if (dragged.edge) saveWidths();
  draggedClick = Boolean(dragged.moved);
  dragged = null;
  delete body.dataset.dragged;
}

// ---- The widths of the columns ----

/**
 * Is where the edges are at first: how wide the left and the right column are, and which part of
 * the height the iterations have above the files.
 */
const WIDTHS = { left: 280, right: 340, files: 0.5 };
const widths = { ...WIDTHS };
const limit = (value: number, least: number, most: number) =>
  Math.min(Math.max(value, least), most);

/** Is an edge between the columns. */
type Edge = keyof typeof WIDTHS;

/** Returns whether `name` is that of an edge. */
const isEdge = (name: string | undefined): name is Edge =>
  name !== undefined && Object.hasOwn(WIDTHS, name);

/** Takes the widths kept from the last time; what makes no sense there is left out. */
function readWidths(): void {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem("widths") ?? "null") ?? {};
    for (const edge of Object.keys(WIDTHS).filter(isEdge)) {
      const value: unknown =
        typeof kept === "object" && kept !== null ? Reflect.get(kept, edge) : undefined;
      if (typeof value === "number" && Number.isFinite(value)) widths[edge] = within(edge, value);
    }
  } catch {
    // The first ones are good.
  }
}

function saveWidths(): void {
  localStorage.setItem("widths", JSON.stringify(widths));
}

/** Returns `value` as wide as the column of `edge` may be. */
function within(edge: Edge, value: number): number {
  return edge === "files" ? limit(value, 0.15, 0.85) : limit(value, 180, 600);
}

/** Puts the widths: in a narrow window the right column gives way first, then the left one. */
function showWidths(): void {
  const room = part("review").clientWidth - 320;
  const right = limit(room - widths.left, 180, widths.right);
  const left = limit(room - right, 180, widths.left);
  const { style } = part("review");
  style.setProperty("--left", `${String(left)}px`);
  style.setProperty("--right", `${String(right)}px`);
  style.setProperty("--files", `${String(widths.files * 100)}%`);
}

function moveEdge(edge: Edge, x: number, y: number): void {
  const seen = part("review").getBoundingClientRect();
  const { style } = part("review");
  const now = (name: string) => Number.parseFloat(style.getPropertyValue(name));
  const room = seen.width - 320;
  if (edge === "left") {
    widths.left = within(edge, Math.min(x - seen.left, room - now("--right")));
  } else if (edge === "right") {
    widths.right = within(edge, Math.min(seen.right - x, room - now("--left")));
  } else {
    widths.files = within(edge, (y - seen.top) / seen.height);
  }
  showWidths();
}

function resetEdge(edge: Edge): void {
  widths[edge] = WIDTHS[edge];
  showWidths();
  saveWidths();
}

// ---- The beginning ----

for (const column of document.querySelectorAll(".column")) {
  if (column instanceof HTMLElement) {
    column.acts = { click: { do: "focus", column: column.dataset.column } };
  }
}
body.dataset.sent = String(count);
lines.begin(part("lines"));
readWidths();
showWidths();
new ResizeObserver(() => {
  showWidths();
  among.fitField();
}).observe(part("review"));

document.addEventListener("click", onClick);
document.addEventListener("dblclick", onDoubleClick);
document.addEventListener("contextmenu", onMenu);
document.addEventListener("pointerdown", onPress);
document.addEventListener("pointerdown", keepFocus);
document.addEventListener("mousedown", keepFocus);
document.addEventListener("pointermove", onMove);
document.addEventListener("pointerup", letGo);
document.addEventListener("pointercancel", letGo);
document.addEventListener("keydown", onKey);
document.addEventListener("input", onInput);
document.addEventListener("beforepaste", onPaste);
document.addEventListener("paste", onPaste);

const pictures = new Channel<Picture>();
pictures.onmessage = accept;
invoke("start", { pictures }).catch(stop);
