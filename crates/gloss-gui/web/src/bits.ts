// The small pieces every part of the page is drawn with.

import { fill, h } from "./fill.js";
import type { Child, Props, Spec } from "./fill.js";
import type { Action } from "./view.js";

/** Is what a field nobody should correct as they type has. */
export const AUTO_OFF = {
  autocorrect: "off",
  autocapitalize: "off",
  autocomplete: "off",
  spellcheck: "false",
};

/** Returns the element `id`: it is in index.html, or drawn before it is asked for. */
export const part = (id: string): HTMLElement => {
  const found = document.getElementById(id);
  if (!found) throw new Error(`#${id} is not on the page`);
  return found;
};

/** Makes `parent` have `children`, what is empty among them left out. */
export function drawIn(parent: Node, children: Child[]): void {
  fill(parent, h("div", {}, children).children);
}

/** Describes a button that does `action`: with another action it is another button. */
export function button(words: Child, action: Action, props?: Props): Spec {
  return h(
    "button",
    {
      type: "button",
      key: `do ${JSON.stringify(action)}`,
      "data-do": action.do,
      "data-does": action.does,
      click: action,
      ...props,
    },
    words,
  );
}

/** Describes the sign that the agent is at work. */
export function spinner(): Spec {
  return h("i", { class: "spinner", key: "spinner" });
}
