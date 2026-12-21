// Draws the sections of a picture that stand in their own places: the top bar, the lists, the head
// of the lines, the sheet, what is below the columns, the waiting and the error. What is among the
// lines is in among.ts, what pops up in popups.ts, the manager in manager.ts.
//
// A function that draws by sections gets all the parts of the page: what it draws by has come by
// then, and without it there is nothing to draw.

import { AUTO_OFF, button, drawIn, part, spinner } from "./bits.js";
import { fill, h } from "./fill.js";
import type { Child, Spec } from "./fill.js";
import { drawList, idsOf } from "./lists.js";
import { pathOf } from "./view.js";
import type { Action, Dialogs, Parts, Tour, TourRow, Tours, View } from "./view.js";

// ---- The top bar ----

/** Draws the bar on top, the title of the window: the session, the switch and the agent. */
export function drawTop({ app, iterations, status }: Partial<Parts>): void {
  if (!app) return;
  const managing = app.view === "manager";
  const agent = status?.agent;
  const asks = agent?.pill_does === "answer";
  const pill =
    agent?.pill &&
    (asks
      ? button(
          agent.pill,
          { do: "agent", does: "answer" },
          { class: "pill ask", title: agent.given },
        )
      : h("span", { class: "pill", key: "pill", title: agent.given }, spinner(), agent.pill));
  const send = agent?.does === "send";

  drawIn(part("top"), [
    h("span", { class: "lights" }),
    h("b", { class: "brand" }, "gloss"),
    iterations && h("span", { class: "dim" }, "/"),
    iterations &&
      button(
        [h("span", { class: "dim" }, "Session"), h("span", { class: "name" }, iterations.session)],
        { do: "sessions" },
        { class: "ghost session", "aria-haspopup": "menu", title: "Sessions" },
      ),
    h("span", { class: "gap" }),
    h(
      "div",
      { class: "switch seg" },
      button("Review", { do: "close_manager" }, { "aria-pressed": String(!managing) }),
      button("Files", { do: "manager" }, { "aria-pressed": String(managing) }),
    ),
    pill,
    agent &&
      button(
        send ? agent.text : ["■ ", agent.text],
        { do: "agent", does: agent.does },
        {
          class: send && agent.off === null ? "main agent-button" : "agent-button",
          disabled: agent.off !== null,
          title: agent.off,
        },
      ),
    button("?", { do: "help" }, { class: "icon help-button", title: "Mouse and keys" }),
  ]);
}

// ---- The columns ----

/** Is what a column has: its head, what stands above its rows, and the rows. */
interface Described {
  head: Child;
  above?: Spec[];
  rows: Spec[];
}

/**
 * Draws the column `id`: its head, what stands above its rows, and the rows. `whose` and
 * `selected` are those of [`drawList`].
 */
function column(
  id: string,
  {
    head,
    above = [],
    rows,
    empty,
    whose,
    selected,
  }: Described & { empty?: string | undefined; whose: unknown; selected: string[] },
): void {
  const find = () => part(id).querySelector(".rows");
  drawList(find, whose, selected, () => {
    fill(part(id), [
      h("header", { class: "head" }, head),
      ...above,
      h(
        "div",
        { class: "rows", role: "listbox" },
        rows.length ? rows : empty && h("p", { class: "empty" }, empty),
      ),
    ]);
  });
}

export function drawIterations({ iterations }: Partial<Parts>): void {
  if (!iterations) return;
  const [first, last] = iterations.selected ?? [];
  const rows = iterations.rows.map((row, index) => {
    const on = first !== undefined && last !== undefined && index >= first && index <= last;
    return h(
      "div",
      {
        class: "row iteration",
        role: "option",
        key: row.id,
        "data-id": row.id,
        "aria-selected": String(on),
        click: { do: "iteration", iteration: row.id },
        shift: { do: "range", iteration: row.id },
      },
      h("b", { class: "number" }, `#${String(row.number)}`),
      h("span", { class: "count" }, row.files, row.reviewed && h("span", { class: "done" }, " ✓")),
      row.open > 0 && h("span", { class: "open" }, `${String(row.open)} open`),
    );
  });

  column("iterations", {
    head: [
      h("h2", {}, "Iterations"),
      h("span", { class: "gap" }),
      iterations.range &&
        button("×", { do: "drop_range" }, { class: "cross", title: "Drop the range" }),
    ],
    rows,
    empty: iterations.empty,
    whose: iterations.session,
    selected: idsOf(iterations.rows, iterations.selected ?? []),
  });
}

export function drawFiles({ files }: Partial<Parts>): void {
  if (!files) return;
  const rows = files.rows.map((row, index) =>
    h(
      "div",
      {
        class: "row file",
        role: "option",
        key: row.id,
        "data-id": row.id,
        "aria-selected": String(index === files.selected),
        title: pathOf(row),
        click: { do: "file", file: row.id },
      },
      files.iteration !== null &&
        h(
          "span",
          {
            class: "check",
            key: "check",
            role: "checkbox",
            "aria-checked": String(row.reviewed),
            "data-do": "reviewed",
            title: row.reviewed ? "Viewed" : "Mark viewed",
            click: {
              do: "reviewed",
              iteration: files.iteration,
              file: row.id,
              on: !row.reviewed,
            },
          },
          h("span", {}, row.reviewed && "✓"),
        ),
      h("span", { class: "letter", "data-letter": row.letter }, row.letter),
      h("span", { class: "name" }, row.name),
      h("span", { class: "dir" }, row.dir),
      h(
        "span",
        { class: "changed" },
        row.added === null ? "—" : `+${String(row.added)} −${String(row.removed)}`,
      ),
    ),
  );

  column("files", {
    head: [h("h2", {}, "Changed files")],
    rows,
    empty: "no files",
    whose: files.iteration,
    selected: idsOf(files.rows, [files.selected]),
  });
}

/** Describes the tabs of the right column. */
function tabs({ tabs, right }: Partial<Parts>): Spec[] {
  const touring = right?.kind !== "dialogs";
  const tab = (
    words: string,
    count: number | undefined,
    on: boolean,
    action: Action,
    dot = false,
  ) =>
    button(
      [
        words,
        " ",
        h("span", { class: "count" }, String(count ?? 0)),
        dot && h("i", { class: "dot", "aria-label": "new" }),
      ],
      action,
      { role: "tab", "aria-selected": String(on), class: "tab" },
    );

  return [
    tab("Dialogs", tabs?.dialogs, !touring, { do: "close_tours" }),
    tab("Tours", tabs?.tours, touring, { do: "tours" }, Boolean(tabs?.new)),
  ];
}

export function drawRight(parts: Partial<Parts>): void {
  const { right } = parts;
  if (!right) return;
  const drawn =
    right.kind === "dialogs" ? dialogs(right) : right.kind === "tours" ? tours(right) : tour(right);

  column("right", {
    ...drawn,
    head: [h("div", { class: "tabs", role: "tablist" }, tabs(parts)), drawn.head],
    empty: right.empty,
    whose: `${right.kind} ${String(right.tour)}`,
    selected: idsOf(right.rows, [right.selected]),
  });
}

/** Describes the list of dialogs, with the drafts of new ones below them. */
function dialogs(right: Dialogs): Described {
  const rows = right.rows.map((row, index) =>
    h(
      "div",
      {
        class: "row dialog",
        role: "option",
        key: row.id,
        "data-id": row.id,
        "data-open": String(row.open),
        "data-waits": row.waits,
        "aria-selected": String(index === right.selected),
        click: { do: "dialog", dialog: row.id },
        double: { do: "open_dialog", dialog: row.id },
      },
      h(
        "div",
        { class: "place" },
        h("i", { class: "bar" }),
        h("span", { class: "path" }, row.place),
        // It opens the reply where it lies, as "Reply…" does.
        row.draft &&
          h(
            "span",
            { class: "tag", key: "draft", click: { do: "reply", dialog: row.id } },
            "draft",
          ),
        h("span", { class: "gap" }),
        h(
          "span",
          { class: "meta" },
          [row.from, String(row.messages)].filter((one) => one !== null).join(" · "),
        ),
      ),
      h("div", { class: "first", title: row.first }, row.first),
    ),
  );

  return {
    head: h(
      "div",
      { class: "filter" },
      "Show ",
      button(
        [right.closed ? "All" : "Open", " ▾"],
        { do: "menu", text: "closed" },
        { class: "ghost small" },
      ),
    ),
    rows: [...rows, ...right.drafts.map(draftRow)],
  };
}

/** Describes the row of a draft of a new dialog. */
function draftRow(draft: Dialogs["drafts"][number]): Spec {
  return h(
    "div",
    {
      class: "row draft",
      key: `draft ${String(draft.id)}`,
      "data-draft": draft.id,
      click: { do: "draft", draft: draft.id },
    },
    h(
      "div",
      { class: "place" },
      h("i", { class: "bar" }),
      h("span", { class: "path" }, draft.place),
      h("span", { class: "tag" }, "draft"),
    ),
    h("div", { class: "first", title: draft.first }, draft.first),
  );
}

/** Describes the question of a tour, with its iteration and whether it is new. */
function question(tour: TourRow | Tour): Spec {
  return h(
    "div",
    { class: "question" },
    tour.new && h("span", { class: "tag" }, "new"),
    tour.number && h("span", { class: "number" }, tour.number),
    h("b", {}, tour.question),
  );
}

/** Describes the list of tours. */
function tours(right: Tours): Described {
  const rows = right.rows.map((row, index) =>
    h(
      "div",
      {
        class: "row tour",
        role: "option",
        key: row.id,
        "data-id": row.id,
        "aria-selected": String(index === right.selected),
        click: { do: "enter_tour", tour: row.id },
        double: { do: "enter_tour", tour: row.id },
      },
      question(row),
      h("div", { class: "first" }, row.count),
    ),
  );

  return { head: [], rows };
}

/** Describes a tour with its stops. */
function tour(right: Tour): Described {
  const rows = right.rows.map((row, index) =>
    h(
      "div",
      {
        class: "row stop",
        role: "option",
        key: index,
        "data-id": index,
        "aria-selected": String(index === right.selected),
        click: { do: "stop", tour: right.tour, stop: index },
      },
      h("span", { class: "lead" }, right.ordered ? `${String(index + 1)}.` : "·"),
      h(
        "div",
        { class: "what" },
        h("div", { class: "path" }, row.place),
        row.note && h("div", { class: "note" }, row.note),
      ),
    ),
  );

  return {
    head: h(
      "div",
      { class: "filter" },
      button("‹ Tours", { do: "tours" }, { class: "ghost small" }),
      h("span", { class: "gap" }),
      button(
        "⋯",
        { do: "menu", text: "tour" },
        { class: "icon", title: "More", "data-text": "tour" },
      ),
    ),
    above: [h("div", { class: "above", key: `tour ${String(right.tour)}` }, question(right))],
    rows,
  };
}

/** Draws the head of the column of lines: the file, its views, and the bar of an edit or a tour. */
export function drawLinesHead({ lines, place, files, edit, right }: Partial<Parts>): void {
  if (!lines || !place) return;
  const { view, version } = lines;
  const { title, views } = place;
  const one = (word: string, name: "diff" | "file") =>
    button(
      word,
      { do: "view", view: name, version },
      { "aria-pressed": String(views && view === name), disabled: !views },
    );
  const shown = files?.selected === null ? undefined : files?.rows[files.selected];
  const counts =
    shown && shown.id === lines.file && shown.added !== null
      ? `+${String(shown.added)} −${String(shown.removed)}`
      : null;
  const cut = title.lastIndexOf("/");

  const head = part("lines").querySelector(".head");
  // The lines have put it at the beginning.
  if (!head) return;
  drawIn(head, [
    h(
      "div",
      { class: "file-head" },
      h(
        "h2",
        { class: "path", title },
        h(
          "bdi",
          { dir: "ltr" },
          h("span", { class: "dim" }, title.slice(0, cut + 1)),
          h("b", {}, title.slice(cut + 1)),
        ),
      ),
      counts && h("span", { class: "counts" }, counts),
      h("span", { class: "gap" }),
      h("span", { class: "views seg" }, one("Diff", "diff"), one("File", "file")),
    ),
    edit && editBar(edit),
    right?.kind === "tour" && tourBar(right),
  ]);
}

/** Describes the bar of the edits of a dialog. */
function editBar(edit: NonNullable<Parts["edit"]>): Spec {
  return h(
    "div",
    { class: "bar-edit", key: "edit" },
    h(
      "div",
      { class: "bar-line" },
      h("span", { class: "words" }, edit.title),
      h("span", { class: "gap" }),
      button(`✕ ${edit.back ?? "Back"}`, { do: "close_edits" }, { class: "ghost small" }),
    ),
    h(
      "div",
      { class: "bar-line" },
      h(
        "span",
        { class: "seg edits" },
        edit.rows.map((row, index) =>
          button(
            row.file,
            { do: "edit", edit: row.id },
            { "aria-pressed": String(index === edit.selected) },
          ),
        ),
      ),
      h("span", { class: "gap" }),
      button("Comment on this edit", { do: "about_edit" }, { class: "small" }),
    ),
  );
}

/** Describes the bar of a tour that is read. */
function tourBar(right: Tour): Spec {
  const at = right.selected ?? 0;
  const stop = (to: number) => ({ do: "stop", tour: right.tour, stop: to });

  return h(
    "div",
    { class: "bar-tour", key: "tour" },
    h(
      "span",
      { class: "words" },
      h("b", {}, "Tour "),
      right.question,
      ` · stop ${String(at + 1)} of ${String(right.rows.length)} · read only`,
    ),
    h("span", { class: "gap" }),
    button("‹ Prev", stop(at - 1), { class: "ghost small", disabled: at <= 0 }),
    button("Next ›", stop(at + 1), { class: "ghost small", disabled: at + 1 >= right.rows.length }),
    button("✕ Exit tour", { do: "close_tours" }, { class: "ghost small" }),
  );
}

/** Draws the sheet that asks whether to leave, on top of the window. */
export function drawSheet({ app, status }: Partial<Parts>): void {
  // Once the window closes, what was asked is answered.
  const shown = app?.error === null && app.view !== "leaving";
  const asked = status?.question?.closing && shown ? status.question : null;
  const root = part("sheet");
  root.hidden = !asked;
  if (!asked) {
    fill(root, []);
    return;
  }
  fill(root, [
    h(
      "div",
      { class: "card sheet", role: "alertdialog", key: `sheet ${String(asked.id)}` },
      h("p", { class: "ask" }, "Leave the review?"),
      h("p", { class: "said" }, asked.text),
      h(
        "div",
        { class: "does" },
        button(asked.yes, { do: "answer", question: asked.id, yes: true }),
        button(asked.no, { do: "answer", question: asked.id, yes: false }, { class: "main" }),
      ),
    ),
  ]);
}

// ---- Below the columns ----

export function drawStatus({ status }: Partial<Parts>): void {
  if (!status) return;
  const { notice, parts } = status;
  const known = parts
    .filter(({ kind }) => kind === "footprint" || kind === "later")
    .map(({ kind, text }) =>
      h(
        "span",
        { class: `known ${kind}`, key: kind, title: kind === "later" ? "run gloss update" : text },
        text,
      ),
    );

  drawIn(part("status"), [
    notice !== null && h("div", { class: "words notice", key: "notice" }, "⚠ ", notice),
    notice !== null &&
      button("×", { do: "drop_notice", text: notice }, { class: "cross", title: "Put away" }),
    h("span", { class: "working", key: "working" }, "Working…"),
    h("span", { class: "gap", key: "gap" }),
    h("div", { class: "parts", key: "parts" }, known),
  ]);
}

// ---- Over everything ----

/** Draws what the person waits for, or the folder to open when there is no project. */
export function drawWait({ app, deleting }: Partial<Parts>): void {
  if (!app) return;
  const root = part("wait");
  root.dataset.view = app.view;
  if (app.view === "closed") {
    fill(root, [
      h(
        "div",
        { class: "card", key: "closed" },
        h("p", { class: "ask" }, app.why),
        h("p", { class: "folder" }, app.folder),
        h("label", { for: "project-folder" }, "Folder of the project"),
        h(
          "div",
          { class: "does" },
          h("input", { id: "project-folder", key: "project-folder", type: "text", ...AUTO_OFF }),
          button("Open", { do: "open" }, { class: "main" }),
        ),
        h("p", { class: "working" }, "Working…"),
      ),
    ]);
    return;
  }

  const waiting: Partial<Record<View, string>> = {
    looking: "Looking for files…",
    shrinking: "Shrinking the database…",
    leaving: "Closing…",
  };
  const words = waiting[app.view];
  const [done, all] = deleting ?? [0, 0];
  const grouped = (number: number) => String(number).replace(/\B(?=(\d{3})+$)/g, " ");
  fill(root, [
    h(
      "div",
      { class: "card waiting", key: "waiting" },
      words ?? [
        h("p", {}, "Deleting from history"),
        h("progress", { max: all || 1, value: done }),
        h("p", { class: "count" }, `${grouped(done)} / ${grouped(all)} files`),
      ],
    ),
  ]);
}

/**
 * Draws the error over everything. When it was asked whether to leave, the question is beside it:
 * the sheet is not in sight.
 */
export function drawError({ app, status }: Partial<Parts>): void {
  if (!app) return;
  const asked = status?.question?.closing ? status.question : null;
  fill(part("error"), [
    h(
      "div",
      { class: "card", role: "alertdialog", key: "error" },
      h("p", { class: "ask" }, "gloss could not read the history"),
      h("p", { class: "said" }, app.error),
      h("p", { class: "dim" }, "What you typed is kept."),
      asked && h("p", { class: "ask", key: "ask" }, asked.text),
      h(
        "div",
        { class: "does" },
        asked
          ? [
              button("Leave", { do: "answer", question: asked.id, yes: true }),
              button("Stay", { do: "answer", question: asked.id, yes: false }),
            ]
          : button("Leave", { do: "leave" }),
        button(
          ["Try again ", h("span", { class: "kbd" }, "↩")],
          { do: "retry" },
          { class: "main" },
        ),
      ),
    ),
  ]);
}

/** Draws that there is nobody to talk to any more. */
export function drawStopped(): void {
  fill(part("error"), [
    h(
      "div",
      { class: "card", role: "alertdialog", key: "stopped" },
      h("p", { class: "said" }, "gloss stopped working. Close this window and open it again."),
    ),
  ]);
}
