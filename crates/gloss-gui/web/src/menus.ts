// What the menus of the window offer: the items of each, what they do, and why one can not be
// chosen. How a menu is drawn and chosen in is in popups.ts.

import { isUnsent, linesWords } from "./among.js";
import * as lines from "./lines.js";
import type { Item } from "./popups.js";
import { pathOf } from "./view.js";
import type { Action, Parts } from "./view.js";

/** Returns the items of the menu a button opens, which `action` names. */
export function menuOf(action: Action, parts: Partial<Parts>): Item[] {
  const right = parts.right;
  if (action.text === "closed") {
    return [
      { text: "Open", actions: [{ do: "closed", on: false }] },
      { text: "All", actions: [{ do: "closed", on: true }], key: "r" },
    ];
  }
  if (action.text === "tour" && right?.kind === "tour") {
    return [
      { text: "Delete tour…", actions: [{ do: "ask_delete_tour", tour: right.tour }], key: "d" },
    ];
  }
  if (action.text === "message" && action.message !== undefined && action.dialog !== undefined) {
    const { message, dialog } = action;
    const thread = parts.threads?.find((one) => one.dialog === dialog);
    // Asked of the message being edited, the question keeps what is written: nothing is lost.
    const edited = thread?.feed.some((entry) => entry.id === message && entry.editing) ?? false;
    const off = !edited && isUnsent(parts, dialog) ? "Your reply would be lost" : null;
    return [
      { text: "Edit message", actions: [{ do: "edit_message", message: action.message }], off },
      { text: "Delete…", actions: [{ do: "ask_delete", message: action.message }], off },
    ];
  }
  return [];
}

/** Returns the items of the menu of the row `actor` under the mouse; none for that of the system. */
export function itemsOf(actor: HTMLElement, parts: Partial<Parts>): Item[] {
  const id = Number(actor.dataset.id);
  if (actor.matches(".iteration")) {
    const rows = parts.iterations?.rows ?? [];
    const index = rows.findIndex((one) => one.id === id);
    const [from, to] = parts.iterations?.selected ?? [];
    const alone = from === to && from === index;
    return [
      {
        text: "Select range from here",
        actions: [{ do: "range", iteration: id }],
        off: alone ? "It is the one selected" : null,
      },
      { text: "Copy iteration number", copy: String(rows[index]?.number ?? "") },
    ];
  }
  if (actor.matches(".file")) return fileItems(id, parts);
  if (actor.matches(".dialog")) {
    const row =
      parts.right?.kind === "dialogs" ? parts.right.rows.find((one) => one.id === id) : undefined;
    return [
      { text: "Reply", actions: [{ do: "reply", dialog: id }], key: "↩" },
      {
        text: row?.open === false ? "Reopen" : "Close dialog",
        actions: [{ do: "state", dialog: id, open: row?.open === false }],
        key: "x",
      },
      ...(row?.edits
        ? [{ text: "Show edits", actions: [{ do: "edits", dialog: id }], key: "t" }]
        : []),
    ];
  }
  if (actor.matches(".node")) {
    const row = parts.tree?.rows.find((one) => one.node === id);
    return [
      {
        text: row?.mark === "none" ? "Follow" : "Stop following",
        actions: [{ do: "follow", node: id }],
      },
      {
        text: "Delete history…",
        actions: [{ do: "forget", node: id }],
        off: row?.kept ? null : "No history is kept",
      },
    ];
  }
  return [];
}

/** Returns the items of the menu of the file `id`. */
function fileItems(id: number, { files, lines: shown }: Partial<Parts>): Item[] {
  const row = files?.rows.find((one) => one.id === id);
  if (!files || !row) return [];
  const iteration = files.iteration;
  return [
    {
      text: row.reviewed ? "Mark not viewed" : "Mark viewed",
      actions:
        iteration === null ? [] : [{ do: "reviewed", iteration, file: id, on: !row.reviewed }],
      off: iteration === null ? "A range has no marks" : null,
    },
    {
      text: "Open whole file",
      actions: [
        { do: "file", file: id },
        { do: "view", view: "file", version: shown?.file === id ? shown.version : null },
      ],
    },
    { text: "Copy path", copy: pathOf(row) },
  ];
}

/**
 * Returns the items of the menu of the lines, about the selected ones or the line under the cursor;
 * with "Copy" first when `copy`. Without lines it has only what can not be done.
 */
export function lineItems(parts: Partial<Parts>, copy: boolean): Item[] {
  const { place, status, lines: shown } = parts;
  const why = status?.why ?? "select a line first";
  const version = lines.version();
  const [from, to] = place?.selection ?? [place?.cursor ?? 0, place?.cursor ?? 0];
  const words = shown ? linesWords(shown.rows, from, to) : null;
  const here: Item = {
    text: `Comment on ${words ?? "lines…"}`,
    actions: [{ do: "here", version, line: null }],
    off: status?.here === null || words === null ? why : null,
  };
  if (!place || !shown || shown.rows.length === 0) return [here];
  const clear: Item = {
    text: "Clear selection",
    actions: [{ do: "cursor", version, line: place.cursor }],
    off: place.selection ? null : "Nothing is selected",
  };
  return [...(copy ? [{ text: "Copy", selection: true }] : []), here, clear];
}
