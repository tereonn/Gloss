// Draws what pops up over the columns: what a button on top opens, the menu, and the help. One is
// open at a time; the page knows which, to tell a new one from a picture of the same.

import { AUTO_OFF, button, part } from "./bits.js";
import { fill, h } from "./fill.js";
import type { Child, Gesture, Spec } from "./fill.js";
import { drawList, idsOf } from "./lists.js";
import type {
  Action,
  HelpWindow,
  Parts,
  PermissionWindow,
  Question,
  SessionsWindow,
} from "./view.js";

/** Is an item of a menu: what it does, the key that does the same, and why it can not. */
export interface Item {
  text: string;
  /** Is what it does, one after another; none for what the page does itself. */
  actions?: Action[];
  /** Is the text it copies; with `selection` it copies what is selected. */
  copy?: string;
  selection?: boolean;
  key?: string;
  /** Is why it can not be chosen; it can when there is none. */
  off?: string | null;
}

/** Is a menu: its items, where it opens, and which item is chosen with the keys. */
export interface Menu {
  items: Item[];
  x: number;
  y: number;
  chosen: number;
}

/** Is which popup is drawn, to tell a new one from a picture of the same. */
let opened: string | null = null;

/** Is the open menu; null when there is none. */
let menu: Menu | null = null;

/** Opens `next`, or closes the menu when it is null. */
export function drawMenu(next: Menu | null, parts: Partial<Parts>): void {
  menu = next;
  drawPopup(parts);
}

/** Returns the open menu; null when there is none. */
export function openMenu(): Menu | null {
  return menu;
}

/** Moves the item chosen with the keys `by` items, past those that can not be chosen. */
export function stepMenu(by: number, parts: Partial<Parts>): void {
  if (!menu) return;
  const { items } = menu;
  const count = items.length;
  // With none chosen yet, ↑ comes to the last item and ↓ to the first.
  const from = menu.chosen >= 0 ? menu.chosen : by < 0 ? count : -1;
  for (let step = 1; step <= count; step += 1) {
    const next = (((from + by * step) % count) + count) % count;
    if (!items[next]?.off) {
      menu.chosen = next;
      break;
    }
  }
  drawPopup(parts);
}

/** Returns which popup `parts` have by a button on top, and what a click outside of it does. */
function popupOf(
  parts: Partial<Parts>,
): { now: string; outside: Gesture; anchor: string; spec: Child[] } | null {
  const { window, status } = parts;
  const asked = status?.question?.kind === "leave" ? null : (status?.question ?? null);
  if (window?.kind === "sessions") {
    return {
      now: "sessions",
      outside: { do: "close_sessions" },
      anchor: '[data-do="sessions"]',
      spec: sessionsWindow(window, status?.notice ?? null),
    };
  }
  if (window?.kind === "permission") {
    return {
      now: `permission ${String(window.asked)}`,
      outside: { do: "put_off" },
      anchor: ".pill",
      spec: permission(window),
    };
  }
  if (asked) {
    return {
      now: `question ${String(asked.id)}`,
      outside: { do: "answer", question: asked.id, yes: false },
      anchor: asked.kind === "delete_tour" ? '[data-do="menu"][data-text="tour"]' : ".agent-button",
      spec: questionPopup(asked),
    };
  }
  return null;
}

/** Returns whether a popup by a button on top is open: it hears the keys before the field. */
export function isAbove(parts: Partial<Parts>): boolean {
  return popupOf(parts) !== null || parts.window?.kind === "help";
}

/** Draws what is open by a button on top, or the menu; and the help over the window. */
export function drawPopup(parts: Partial<Parts>): void {
  const root = part("popup");
  const found = popupOf(parts);
  const now = found?.now ?? (menu ? "menu" : null);
  if (found && now !== opened) menu = null;
  opened = now;
  root.hidden = now === null;
  root.acts = { click: found?.outside };
  root.dataset.kind = now?.split(" ")[0] ?? "";
  drawHelp(parts);
  if (now === null) {
    fill(root, []);
    return;
  }

  const draw = () => {
    fill(root, [
      h("div", { class: "popup", key: now, click: {} }, found ? found.spec : menuItems()),
    ]);
  };
  const { window } = parts;
  const rows =
    window?.kind === "sessions"
      ? window.rows
      : window?.kind === "permission"
        ? window.choices
        : null;
  const selected =
    window?.kind === "sessions" || window?.kind === "permission" ? window.selected : null;
  const find = () => root.querySelector(".rows");
  if (found && rows) drawList(find, now, idsOf(rows, [selected]), draw);
  else draw();
  place(root, found?.anchor ?? null, found?.now === "sessions");
}

/**
 * Puts the box of the popup in `root` under the element `anchor`, by its left edge when `left`
 * and by its right one otherwise; with no anchor where the menu opens. It stays in the window.
 */
function place(root: HTMLElement, anchor: string | null, left: boolean): void {
  const box = root.firstElementChild;
  if (!(box instanceof HTMLElement)) return;
  const at = anchor === null ? undefined : document.querySelector(anchor)?.getBoundingClientRect();
  const x = at ? (left ? at.left : at.right - box.offsetWidth) : (menu?.x ?? 0);
  const y = at ? at.bottom + 6 : (menu?.y ?? 0);
  box.style.left = `${String(Math.max(8, Math.min(x, innerWidth - box.offsetWidth - 8)))}px`;
  box.style.top = `${String(Math.max(8, Math.min(y, innerHeight - box.offsetHeight - 8)))}px`;
}

/** Describes the items of the open menu. */
function menuItems(): Spec[] {
  if (!menu) return [];
  const { chosen } = menu;
  return [
    h(
      "div",
      { class: "menu", role: "menu" },
      menu.items.map((item, index) =>
        h(
          "div",
          {
            class: "item",
            key: `${String(index)} ${item.text}`,
            role: "menuitem",
            "data-do": item.actions?.[0]?.do ?? "copy",
            "aria-disabled": String(Boolean(item.off)),
            "data-chosen": index === chosen,
            title: item.off ?? null,
            click: item.off ? {} : { do: "item", choice: index },
          },
          h("span", {}, item.text),
          item.key && h("span", { class: "kb" }, item.key),
        ),
      ),
    ),
  ];
}

/** Describes the question by its button. */
function questionPopup(asked: Question): Spec[] {
  return [
    h("p", { class: "ask" }, asked.text),
    h(
      "div",
      { class: "does" },
      button(asked.no, { do: "answer", question: asked.id, yes: false }),
      button(asked.yes, { do: "answer", question: asked.id, yes: true }, { class: "main" }),
    ),
  ];
}

/**
 * Describes the list of sessions under its button. The question whether to delete one stands in
 * its row; the notice is below the list too: while it is open, it is almost always about it.
 */
function sessionsWindow(window: SessionsWindow, notice: string | null): Child[] {
  const asking = window.confirm !== null && !window.naming;
  const rows = window.rows.map((row, index) => {
    const asked = asking && index === window.selected;
    return h(
      "div",
      {
        class: "row one-session",
        role: "option",
        key: row.id,
        "data-id": row.id,
        "data-session-active": row.active,
        "aria-selected": String(index === window.selected),
        click: asked ? {} : { do: "activate", session: row.id },
      },
      h("span", { class: "state" }, row.active && "●"),
      h("span", { class: "name", title: row.name }, row.name),
      h("span", { class: "mark" }, row.mark),
      h("span", { class: "gap" }),
      asked
        ? confirmDelete(window.confirm)
        : row.deletable &&
            button(
              "🗑",
              { do: "ask_delete_session", session: row.id },
              { class: "icon trash", title: "Delete" },
            ),
    );
  });
  const lost = asking && (window.selected === null || !window.rows[window.selected]);

  return [
    h("div", { class: "rows", role: "listbox" }, rows),
    h(
      "div",
      { class: "below does" },
      window.naming
        ? [
            h("input", {
              id: "session-name",
              key: "session-name",
              type: "text",
              placeholder: "empty: date and time",
              "aria-label": "Name of the new session",
              ...AUTO_OFF,
            }),
            button("Cancel", { do: "cancel_name" }),
            button("Create", { do: "create" }, { class: "main" }),
          ]
        : lost
          ? [h("span", { class: "gap" }), confirmDelete(window.confirm)]
          : button("+ New session…", { do: "start_name" }, { class: "ghost" }),
    ),
    notice !== null && h("p", { class: "notice", key: "notice" }, notice),
  ];
}

/** Describes the question whether to delete a session, `asked`, with its answers. */
function confirmDelete(asked: string | null): Spec[] {
  return [
    h("span", { class: "ask", key: "ask" }, asked),
    button("Keep", { do: "confirm_session", yes: false }),
    button("Delete", { do: "confirm_session", yes: true }, { class: "danger" }),
  ];
}

/** Describes the question of the agent whether it may do something, under the pill. */
function permission(window: PermissionWindow): Spec[] {
  const choices = window.choices.map((words, index) =>
    h(
      "div",
      {
        class: "row choice",
        role: "option",
        key: index,
        "data-id": index,
        "aria-selected": String(index === window.selected),
        click: { do: "choose", choice: index },
        double: { do: "give", asked: window.asked },
      },
      h("span", { class: "kb" }, index < 9 ? String(index + 1) : ""),
      h("span", {}, words),
    ),
  );

  return [
    h("p", { class: "ask" }, "The agent asks"),
    h(
      "div",
      { class: "asked" },
      h("div", { class: "call" }, window.title),
      window.details.length > 0 && h("pre", { class: "details" }, window.details.join("\n")),
    ),
    h("div", { class: "rows choices", role: "listbox" }, choices),
    h(
      "div",
      { class: "does" },
      h("span", { class: "gap" }),
      button("Later", { do: "put_off" }),
      button("Answer", { do: "give", asked: window.asked }, { class: "main" }),
    ),
  ];
}

/** Draws the help in the middle of the window, over a shade. */
function drawHelp({ window }: Partial<Parts>): void {
  const root = part("help");
  const help: HelpWindow | null = window?.kind === "help" ? window : null;
  root.hidden = !help;
  root.acts = { click: help ? { do: "close_help" } : undefined };
  if (!help) {
    fill(root, []);
    return;
  }
  const section = ({ title, rows }: HelpWindow["sections"][number]) =>
    h(
      "section",
      {},
      title && h("h3", {}, title),
      rows.map(([keys, words]) =>
        keys
          ? h("div", { class: "key" }, h("kbd", {}, keys), h("span", {}, words))
          : h("p", {}, words),
      ),
    );
  const [mouse, ...keys] = help.sections;

  fill(root, [
    h(
      "div",
      { class: "card help", role: "dialog", click: {} },
      h(
        "header",
        { class: "title" },
        h("h2", {}, "Mouse and keys"),
        h("span", { class: "gap" }),
        button("×", { do: "close_help" }, { class: "cross", title: "Close" }),
      ),
      h(
        "div",
        { class: "keys" },
        h("div", { class: "side" }, mouse && section(mouse)),
        h(
          "div",
          { class: "side" },
          h("h3", { class: "over" }, "Keys — as in the terminal"),
          keys.map(section),
        ),
      ),
    ),
  ]);
}
