// Draws what stands among the lines of the file: the threads of the dialogs, the input of a dialog
// and the button by the selection. The lines put them in their places.

import { AUTO_OFF, button } from "./bits.js";
import { fill, h } from "./fill.js";
import type { Spec } from "./fill.js";
import { numberOf } from "./lines.js";
import type { Insert } from "./lines.js";
import type { DialogWindow, Entry, Parts, Popup, Row, Thread } from "./view.js";

/** Is how much of the height of the window the input of a dialog grows to. */
const FIELD_MOST = 0.34;

/** Is the threads folded with "⌃", and the closed ones shown with "Show", by their dialogs. */
const folded = new Set<number>();

/** Is whether each thread drawn last was of an open dialog, by its dialog. */
const wasOpen = new Map<number, boolean>();

/** Folds the thread of `dialog`, or shows it again. */
export function fold(dialog: number): void {
  if (!folded.delete(dialog)) folded.add(dialog);
}

/** Is the elements the inserts among the lines are drawn in, by their keys. */
const inserts = new Map<string, HTMLElement>();

/** Returns the input of a dialog of `window`, also under the help or the question of the agent. */
export function writingOf(window: Popup | null | undefined): DialogWindow | null {
  return window?.kind === "dialog" ? window : (window?.under ?? null);
}

/** Returns the words of the lines from `from` to `to`, by their numbers: "line 7", "lines 7–9". */
export function linesWords(rows: readonly Row[], from: number, to: number): string | null {
  const numbers = rows
    .slice(from, to + 1)
    .map((row) => numberOf(row)?.[1])
    .filter((one) => one !== undefined);
  const [first, last] = [numbers[0], numbers[numbers.length - 1]];
  if (first === undefined || last === undefined) return null;
  return first === last ? `line ${String(first)}` : `lines ${String(first)}–${String(last)}`;
}

/**
 * Draws what stands among the lines: the threads, the input of a new dialog, and the button by
 * the selection. Returns them for the lines to put in their places.
 */
export function drawInserts(parts: Partial<Parts>): Insert[] {
  const { threads = [] } = parts;
  const made: Insert[] = [];
  const put = (key: string, before: number, spec: Spec, more: Partial<Insert> = {}) => {
    let element = inserts.get(key);
    if (!element) {
      element = document.createElement("div");
      element.className = "insert";
      inserts.set(key, element);
    }
    fill(element, [spec]);
    made.push({ key, before, element, ...more });
  };

  // A dialog closed or opened again is shown as such: what was folded or shown goes.
  for (const dialog of folded) {
    const thread = threads.find((one) => one.dialog === dialog);
    if (!thread || wasOpen.get(dialog) !== thread.open) folded.delete(dialog);
  }
  wasOpen.clear();
  for (const thread of threads) {
    wasOpen.set(thread.dialog, thread.open);
    const first = thread.lines?.[0];
    put(
      `thread ${String(thread.dialog)}`,
      thread.lines ? thread.lines[1] + 1 : 0,
      drawThread(parts, thread),
      {
        dialog: thread.dialog,
        ...(first === undefined ? {} : { first }),
      },
    );
  }
  const writing = writingOf(parts.window);
  if (
    writing &&
    (writing.at === "lines" || !threads.some((one) => one.dialog === writing.dialog))
  ) {
    put("compose", writing.lines ? writing.lines[1] + 1 : 0, drawCompose(parts));
  }
  const pill = selectionButton(parts);
  if (pill) put("pill", pill.before, pill.spec, { float: true });

  for (const key of inserts.keys()) {
    if (!made.some((one) => one.key === key)) inserts.delete(key);
  }
  return made;
}

/** Describes the button under the selected lines, and where it stands; null when there is none. */
function selectionButton({
  place,
  status,
  lines,
}: Partial<Parts>): { before: number; spec: Spec } | null {
  const selection = place?.selection;
  if (!selection || !status || !lines || !place.views) return null;
  const [from, to] = selection;
  if (status.here === null && status.taken === null) return null;
  const words = linesWords(lines.rows, from, to);
  if (words === null) return null;

  const spec =
    status.here !== null
      ? button(
          [`Comment on ${words}`, h("span", { class: "kbd" }, "↩")],
          { do: "here", version: lines.version, line: null },
          { class: "cpill" },
        )
      : button(
          "A dialog is on these lines — open it",
          { do: "reply", dialog: status.taken ?? 0 },
          { class: "cpill" },
        );
  return { before: to + 1, spec };
}

/** Describes the thread of a dialog. */
function drawThread(parts: Partial<Parts>, thread: Thread): Spec {
  const { right } = parts;
  const row =
    right?.kind === "dialogs" && right.selected !== null ? right.rows[right.selected] : undefined;
  const writing = writingOf(parts.window);
  const shut = !thread.open && !folded.has(thread.dialog);
  const folds = thread.open && folded.has(thread.dialog);
  const props = {
    class: "thread",
    key: `thread ${String(thread.dialog)}`,
    "data-dialog": thread.dialog,
    "data-folded": folds,
    "data-closed": !thread.open,
    "data-selected": row?.id === thread.dialog,
  };
  if (shut || folds) return h("div", props, shortThread(thread, shut));
  const state = { do: "state", dialog: thread.dialog, open: !thread.open };

  return h(
    "div",
    props,
    h(
      "div",
      { class: "thh", click: { do: "dialog", dialog: thread.dialog } },
      h("span", { class: "path" }, thread.place),
      thread.outdated && h("span", { class: "tag dim" }, "outdated"),
      thread.from && h("span", { class: "dim" }, thread.from),
      thread.state && h("span", { class: "state" }, thread.state),
      h("span", { class: "gap" }),
      button(thread.open ? "Close dialog" : "Reopen", state, { class: "small" }),
      button(
        thread.open ? "⌃" : "Hide",
        { do: "fold", dialog: thread.dialog },
        { class: "icon small", title: thread.open ? "Fold" : "Hide" },
      ),
    ),
    thread.feed.map((entry, index) => message(parts, thread, entry, index)),
    writing?.dialog === thread.dialog && writing.at === "thread"
      ? drawCompose(parts)
      : button("Reply…", { do: "reply", dialog: thread.dialog }, { class: "reply" }),
  );
}

/**
 * Describes the one line of `thread` that stands for it: a closed dialog, `shut`, or a folded one.
 */
function shortThread(thread: Thread, shut: boolean): Spec {
  const foldIt = { do: "fold", dialog: thread.dialog };
  if (shut) {
    return h(
      "div",
      { class: "thh", click: { do: "dialog", dialog: thread.dialog } },
      h("span", { class: "dim" }, "✓ Closed dialog"),
      h("span", { class: "path" }, thread.place),
      h("span", { class: "gap" }),
      button("Show", foldIt, { class: "small ghost" }),
      button("Reopen", { do: "state", dialog: thread.dialog, open: true }, { class: "small" }),
    );
  }
  const count = thread.feed.filter((entry) => entry.unanswered === undefined).length;
  const words = [thread.place, `${String(count)} messages`, thread.state].filter(
    (one) => one !== null,
  );
  return h("div", { class: "thh", click: foldIt }, h("span", {}, words.join(" · ")));
}

/** Describes `entry` of the feed of `thread`, the field in its place while it is being edited. */
function message(parts: Partial<Parts>, thread: Thread, entry: Entry, index: number): Spec {
  const files = (list: readonly { id: number; name: string }[]) =>
    list.map((file) =>
      button(
        file.name,
        { do: "open_edit", dialog: thread.dialog, edit: file.id },
        { class: "link" },
      ),
    );
  if (entry.unanswered !== undefined) {
    return h(
      "div",
      { class: "message unanswered", key: `unanswered ${String(index)}` },
      h("div", { class: "text" }, entry.unanswered),
      entry.files.length > 0 && h("div", { class: "edited" }, files(entry.files)),
    );
  }
  const agent = entry.editable === undefined;
  const editing = !agent && entry.editing && writingOf(parts.window) !== null;

  return h(
    "div",
    {
      class: "message",
      key: entry.id,
      "data-id": entry.id,
      "data-who": agent ? "agent" : "reviewer",
      "data-editing": editing,
    },
    h("span", { class: "avatar" }, entry.who.slice(0, 1)),
    h(
      "div",
      { class: "said" },
      h(
        "div",
        { class: "who" },
        h("b", {}, entry.who),
        entry.about && h("span", { class: "dim" }, ` ${entry.about}`),
      ),
      editing ? drawCompose(parts) : h("div", { class: "text" }, entry.text),
      agent &&
        entry.edited &&
        h(
          "div",
          { class: "edited" },
          h("span", { class: "dim" }, entry.edited),
          files(entry.files),
        ),
    ),
    // Also on the one being edited: it can be deleted while it is.
    !agent &&
      entry.editable &&
      button(
        "⋯",
        { do: "menu", text: "message", message: entry.id, dialog: thread.dialog },
        { class: "icon more", title: "More" },
      ),
  );
}

/** Returns the text in the input of a dialog; "" while there is none. */
function written(): string {
  const field = document.getElementById("message");
  return field instanceof HTMLTextAreaElement ? field.value : "";
}

/**
 * Returns whether something of the dialog `dialog` would be lost by another text: a reply is being
 * written in it, or one lies there as a draft.
 */
export function isUnsent(
  { window, drafts = [], threads = [] }: Partial<Parts>,
  dialog: number,
): boolean {
  if (drafts.some((draft) => draft.dialog === dialog)) return true;
  const writing = writingOf(window);
  if (writing?.dialog !== dialog) return false;
  if (!writing.editing) return written() !== "";
  const thread = threads.find((one) => one.dialog === dialog);
  const edited = thread?.feed.find((entry) => entry.editing);
  return written() !== (edited?.text ?? "");
}

/**
 * Describes the input of a dialog: of a new one, a reply, or an edit of a message. The notice is
 * below it too: while it is open, what could not be written is almost always about it.
 */
function drawCompose({ window, status }: Partial<Parts>): Spec {
  // It is drawn only with the window of a dialog.
  const writing = writingOf(window);
  if (!writing) return h("div", { class: "compose" });
  const isNew = writing.dialog === null;
  const notice = status?.notice ?? null;

  return h(
    "div",
    { class: "compose", key: `compose ${writing.at}`, "data-at": writing.at },
    isNew &&
      h(
        "div",
        { class: "thh" },
        h("b", {}, writing.title),
        h("span", { class: "gap" }),
        h("span", { class: "dim" }, "draft kept if you leave"),
      ),
    !isNew && writing.editing && h("div", { class: "about" }, "Editing your message"),
    !isNew && !writing.editing && writing.title && h("div", { class: "about" }, writing.title),
    writing.taken && h("div", { class: "taken" }, writing.taken),
    h(
      "div",
      { class: "writing" },
      h("textarea", {
        id: "message",
        key: "message",
        own: true,
        rows: 1,
        readonly: writing.confirm !== null,
        "aria-label": writing.label ?? "Message",
        placeholder: isNew ? "Write to the agent about these lines…" : "",
        ...AUTO_OFF,
      }),
      writing.confirm
        ? h(
            "div",
            { class: "confirm", role: "alertdialog", key: "confirm" },
            h("span", {}, writing.confirm),
            h("span", { class: "gap" }),
            button("Keep", { do: "confirm", yes: false }),
            button("Delete", { do: "confirm", yes: true }, { class: "danger" }),
          )
        : does(writing),
      notice !== null && h("p", { class: "notice", key: "notice" }, notice),
    ),
  );
}

/** Describes what can be done with what is written in the input of `writing`. */
function does(writing: DialogWindow): Spec {
  const isNew = writing.dialog === null;
  const blank = written().trim() === "";
  const send = isNew ? "Comment" : writing.editing ? "Save" : "Reply";
  const hint = isNew
    ? "⌘↩ comment · Esc keep as draft"
    : writing.editing
      ? "⌘↩ save · Esc cancel"
      : "⌘↩ reply · Esc keep as draft";

  return h(
    "div",
    { class: "does", key: "does" },
    h("span", { class: "dim hint" }, hint),
    h("span", { class: "gap" }),
    isNew
      ? button("Discard", { do: "discard" })
      : button("Cancel", { do: "key", key: "Escape", beside: false }),
    button(send, { do: "send" }, { class: "main", disabled: blank }),
  );
}

/**
 * Gives the input of a dialog its height: it grows with its text up to a third of the window, and
 * scrolls inside after that.
 */
export function fitField(): void {
  const field = document.getElementById("message");
  if (!(field instanceof HTMLTextAreaElement)) return;
  field.style.height = "auto";
  const frame = field.offsetHeight - field.clientHeight;
  const most = Math.floor(window.innerHeight * FIELD_MOST);
  field.style.height = `${String(Math.min(field.scrollHeight + frame, most))}px`;
}
