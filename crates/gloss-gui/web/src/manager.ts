// Draws the manager: the tree of the files gloss follows, drawn by parts as the lines of a file.

import { button, part } from "./bits.js";
import { fill, h } from "./fill.js";
import { drawList } from "./lists.js";
import type { Span } from "./lists.js";
import type { Parts, Tree } from "./view.js";

declare global {
  interface Element {
    /** Is the tree of the manager and its selected node, as they were drawn last. */
    shown?: { tree: Tree; node: number | null | undefined };
  }
}

/** Is the height of a row of the tree of the manager. */
const TREE_ROW = 26;

/** Is how many rows of the tree are drawn out of sight on each side. */
const TREE_SPARE = 20;

/** Takes away what the manager had: it is opened anew the next time. */
export function closeManager(): void {
  fill(part("manager"), []);
}

export function drawManager(parts: Partial<Parts>): void {
  const { tree, node } = parts;
  if (!tree) return;
  const find = () => part("manager").querySelector(".tree");
  drawList(find, "manager", [String(node)], () => {
    fillManager(parts);
    const list = find();
    // `fillManager` has just put it.
    if (!list) return;
    if (!list.shown) {
      // It is called once the tree is there.
      list.places = () =>
        list.shown ? placesInTree(list.shown.tree) : new Map<string | null, Span>();
      list.addEventListener("scroll", drawTree);
      new ResizeObserver(drawTree).observe(list);
    }
    list.shown = { tree, node };
    if (list.firstChild instanceof HTMLElement) {
      list.firstChild.style.height = `${String(tree.rows.length * TREE_ROW)}px`;
    }
  });
  drawTree();
}

/** Returns where the rows of `tree` are, also those that are not drawn. */
function placesInTree(tree: Tree): Map<string | null, Span> {
  return new Map(
    tree.rows.map(({ node }, index) => {
      const top = index * TREE_ROW;
      return [String(node), { top, bottom: top + TREE_ROW }];
    }),
  );
}

/** Draws what the manager has, but the rows of the tree. */
function fillManager({ tree, warning }: Partial<Parts>): void {
  if (!tree) return;
  fill(
    part("manager"),
    [
      h("header", { class: "head" }, h("h2", {}, tree.title)),
      h(
        "div",
        { class: "labels" },
        h("span", { class: "name" }),
        h("span", { class: "files" }, "files"),
        h("span", { class: "kept" }, "history"),
        h("span", { class: "forget" }),
      ),
      tree.rows.length === 0 && h("p", { class: "empty" }, "no files"),
      h("div", { class: "tree", role: "tree" }, h("div", { class: "canvas", own: true })),
      warning &&
        h(
          "div",
          { class: "shade", key: "shade", click: { do: "press", button: "keep" } },
          // A click on the warning itself is no answer.
          h(
            "div",
            { class: "warning", role: "alertdialog", click: {} },
            warning.text
              .split("\n")
              .map((line, index) => h("p", index === 0 ? { class: "ask" } : {}, line)),
            h(
              "div",
              { class: "does" },
              ["keep", "delete"].map((name) =>
                button(
                  name === "keep" ? "Keep" : "Delete",
                  { do: "press", button: name },
                  { class: warning.button === name ? "main" : null },
                ),
              ),
            ),
          ),
        ),
    ].filter((one) => !!one),
  );
}

/** Draws the rows of the tree that are in sight. */
function drawTree(): void {
  const list = part("manager").querySelector(".tree");
  // It is told of its size once more when it is gone; what is in it is drawn with it.
  if (!list?.shown || !list.firstChild) return;
  const { tree, node } = list.shown;
  const first = Math.max(0, Math.floor(list.scrollTop / TREE_ROW) - TREE_SPARE);
  const count = Math.ceil(list.clientHeight / TREE_ROW) + 2 * TREE_SPARE;

  const rows = tree.rows.slice(first, first + count).map((row, index) =>
    h(
      "div",
      {
        class: "row node",
        role: "treeitem",
        key: row.node,
        "data-id": row.node,
        "data-mark": row.mark,
        "aria-selected": String(row.node === node),
        style: `top: ${String((first + index) * TREE_ROW)}px`,
        click: { do: "node", node: row.node },
      },
      h(
        "span",
        { class: "name", style: `padding-left: ${String(row.depth * 18)}px` },
        h(
          "span",
          {
            class: "turn",
            key: "turn",
            "data-do": row.dir ? "open_node" : null,
            click: row.dir ? { do: "open_node", node: row.node, open: !row.open } : undefined,
          },
          h("span", {}, row.dir && (row.open ? "▾" : "▸")),
        ),
        h(
          "span",
          {
            class: "check",
            key: "check",
            role: "checkbox",
            "aria-checked": { all: "true", part: "mixed", none: "false" }[row.mark],
            "data-do": "follow",
            title: row.mark === "none" ? "Follow" : "Leave out",
            click: { do: "follow", node: row.node },
          },
          h("span", {}, { all: "✓", part: "–", none: "" }[row.mark]),
        ),
        h("span", { class: "words", title: row.name }, row.name),
      ),
      h("span", { class: "files" }, row.files),
      h("span", { class: "kept" }, row.kept),
      h(
        "span",
        { class: "forget" },
        row.kept && button("Delete history…", { do: "forget", node: row.node }, { class: "small" }),
      ),
    ),
  );
  fill(list.firstChild, rows);
}
