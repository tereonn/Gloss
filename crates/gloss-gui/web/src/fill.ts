// Draws in place: what is described is put on the page with as few changes as it takes, and an
// element that stays on the page stays the same element. A click is a press and a release on one
// element, and a picture may come between them.

import type { Action } from "./view.js";

/** Is what a gesture on an element does: an action, or nothing, and the element still takes it. */
export type Gesture = Action | Nothing;

/** Is a gesture that does nothing: it has none of the fields of an action. */
export type Nothing = { [Field in keyof Action]?: undefined };

/** Is the actions of the gestures on an element. */
export interface Acts {
  click?: Gesture | undefined;
  shift?: Gesture | undefined;
  double?: Gesture | undefined;
}

/**
 * Is the props of an element: `key`, `own` and the gestures, as `h` tells of them, and its
 * attributes. An attribute that is `true` is put with nothing in it; `false`, null and undefined
 * leave it out.
 */
export interface Props {
  key?: string | number;
  own?: boolean;
  click?: Gesture | undefined;
  shift?: Gesture;
  double?: Gesture;
  [attribute: string]: unknown;
}

/** Is the description of an element. */
export interface Spec {
  tag: string;
  props: Props;
  children: Drawn[];
}

/** Is what is drawn in an element: elements and text. */
export type Drawn = Spec | string | number;

/** Is what may be put among the children as it is: what is empty is left out. */
type Leaf = Drawn | false | null | undefined;

/**
 * Is what may be put among the children: a list is put flat. Lists go three deep at most:
 * TypeScript does not flatten a list that may go deeper and deeper.
 */
export type Child = Leaf | readonly (Leaf | readonly (Leaf | readonly Leaf[])[])[];

declare global {
  interface Node {
    /** Is the key `fill` tells it from its neighbours by. */
    known?: string;
  }
  interface HTMLElement {
    /** Is the actions of the gestures on it. */
    acts?: Acts;
    /** Is the attributes it was given last. */
    dressed?: Readonly<Record<string, unknown>>;
  }
}

/**
 * Describes an element: its tag, its attributes and what is in it, descriptions and strings.
 *
 * `key` tells it from its neighbours; `click`, `shift` and `double` are the actions of the
 * gestures on it; with `own` what is in it is drawn by somebody else. What is empty among
 * `children` is left out.
 */
export function h(tag: string, props: Props, ...children: Child[]): Spec {
  const all = children.flat(Infinity).filter((one): one is Drawn => Boolean(one) || one === 0);

  return { tag, props, children: all };
}

/** Makes `node` as `spec` says; its gestures are kept in `node.acts`. */
function dress(node: HTMLElement, spec: Spec): void {
  const before = node.dressed ?? {};
  const { own, click, shift, double, ...attributes } = spec.props;
  // It tells the element from its neighbours: it is no attribute.
  delete attributes.key;
  node.acts = { click, shift, double };
  for (const name of Object.keys({ ...before, ...attributes })) {
    const now: unknown = attributes[name] ?? false;
    if (now === (before[name] ?? false)) continue;
    // A style is words, or there is none.
    if (name === "style") node.style.cssText = typeof now === "string" ? now : "";
    else if (now === false) node.removeAttribute(name);
    else node.setAttribute(name, now === true ? "" : String(now));
  }
  node.dressed = attributes;
  if (!own) fill(node, spec.children);
}

/**
 * Makes the inside of `parent` as `children` describe it, a list of descriptions and strings.
 *
 * A child without a key is told from its neighbours by its tag and its class.
 */
export function fill(parent: Node, children: readonly Drawn[]): void {
  const counts: Partial<Record<string, number>> = {};
  const wanted = children.map((child): [string, Drawn] => {
    const tag = typeof child === "object" ? child.tag : "#text";
    const props = typeof child === "object" ? child.props : undefined;
    const key = props?.key;
    if (key !== undefined) return [`${tag} ${String(key)}`, child];
    const kind = `${tag}.${String(props?.class)}`;
    counts[kind] = (counts[kind] ?? 0) + 1;
    return [`${kind}#${String(counts[kind])}`, child];
  });

  const keys = new Set(wanted.map(([key]) => key));
  const there = new Map<string, ChildNode>();
  for (const node of [...parent.childNodes]) {
    if (node.known !== undefined && keys.has(node.known) && !there.has(node.known)) {
      there.set(node.known, node);
    } else {
      node.remove();
    }
  }
  let next = parent.firstChild;
  for (const [key, child] of wanted) {
    let node = there.get(key);
    if (!node) {
      node =
        typeof child === "object" ? document.createElement(child.tag) : document.createTextNode("");
      node.known = key;
      there.set(key, node);
    }
    if (typeof child === "object") {
      // The key has the tag in it: what has it is an element.
      if (node instanceof HTMLElement) dress(node, child);
    } else if (node.nodeValue !== String(child)) {
      node.nodeValue = String(child);
    }

    if (node === next) next = next.nextSibling;
    else parent.insertBefore(node, next);
  }
}
