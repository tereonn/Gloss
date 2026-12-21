// How a list that is scrolled is drawn anew and keeps in sight what the person looks at.
//
// Every list that is scrolled is drawn by `drawList`. It keeps on the element of the list, as
// `kept`, what it was when it was drawn last: whose list it was, the ids of its selected rows, the
// first and the last, and its height. A list opened anew is another element, with nothing kept.

/** Is where a row of a list is in it: its top and its bottom. */
export interface Span {
  top: number;
  bottom: number;
}

/** Is what a list was when it was drawn last: whose it was, its selected rows, and its height. */
interface Kept {
  whose: unknown;
  selected: string[];
  height: number;
}

declare global {
  interface Element {
    /** Is what the list was when it was drawn last. */
    kept?: Kept;
    /** Returns where the rows of the list are, when it knows it better than the page. */
    places?: () => Map<string | null, Span>;
  }
}

/** Notes that the height of a list has changed, whatever took the room or gave it back. */
const rooms = new ResizeObserver((changed) => {
  for (const { target: list } of changed) {
    // A list taken away in the meantime has nothing to keep in sight.
    if (!list.isConnected || !list.kept) continue;
    const places = placesIn(list);
    const seen = selectedInSight(list, places, list.kept.height);
    list.kept.height = list.clientHeight;
    for (const id of seen) showRow(list, places.get(id));
  }
});

/**
 * Draws a list with `draw`; `find` returns its element, null while there is none.
 *
 * What the person looks at stays: the first row in sight where it was, unless the list is at its
 * very top, and the selected row in sight. Another selected row is shown, of two that changed the
 * first; so is the selected one of another list, which is told by `whose`. `selected` is the ids
 * of the selected rows, the first and the last.
 */
export function drawList(
  find: () => Element | null,
  whose: unknown,
  selected: string[],
  draw: () => void,
): void {
  const old = find();
  const before = old?.kept;
  const top = old?.scrollTop ?? 0;
  const places = before ? placesIn(old) : new Map<string | null, Span>();
  const seen = before ? selectedInSight(old, places, before.height) : [];

  draw();
  const list = find();
  // `draw` has just put it.
  if (!list) return;
  const same = list === old && before?.whose === whose;
  if (!list.kept) rooms.observe(list);
  list.kept = { whose, selected, height: list.clientHeight };

  const now = placesIn(list);
  if (same && top > 0) {
    const stays = [...places].find(([id, place]) => place.bottom > top && now.has(id));
    const there = stays && now.get(stays[0]);
    if (stays && there) list.scrollTop = top + there.top - stays[1].top;
  }
  const other = selected.find((id, index) => !same || id !== before?.selected[index]);
  for (const id of other === undefined ? seen : [other]) showRow(list, now.get(id));
}

/**
 * Returns where the rows of `list` are in it, by their ids: their tops and bottoms. The first one
 * is from the very top, with the edge above it.
 */
function placesIn(list: Element): Map<string | null, Span> {
  if (list.places) return list.places();
  const start = list.getBoundingClientRect().top - list.scrollTop;
  const rows = [...list.querySelectorAll("[data-id]")];

  return new Map(
    rows.map((row, index) => {
      const { top, bottom } = row.getBoundingClientRect();
      return [
        row.getAttribute("data-id"),
        { top: index === 0 ? 0 : top - start, bottom: bottom - start },
      ];
    }),
  );
}

/** Returns the ids of the selected rows of `list` that were all in sight in its `height`. */
function selectedInSight(
  list: Element,
  places: Map<string | null, Span>,
  height: number,
): string[] {
  const { scrollTop, kept } = list;
  if (!kept) return [];

  return kept.selected.filter((id) => {
    const place = places.get(id);
    // The browser rounds what it scrolls to.
    return place && place.top >= scrollTop - 1 && place.bottom <= scrollTop + height + 1;
  });
}

/**
 * Returns the ids of those of `rows` that are at `indexes`, as the page has them. A stop of a tour
 * and an answer to the agent have no id but their place.
 */
export function idsOf(
  rows: readonly ({ id?: number | undefined } | string)[],
  indexes: readonly (number | null | undefined)[],
): string[] {
  return indexes.flatMap((index) => {
    const row = index === null || index === undefined ? undefined : rows[index];
    if (row === undefined) return [];
    return [String((typeof row === "string" ? undefined : row.id) ?? index)];
  });
}

/** Scrolls `list` as little as it takes to show the row that is at `place`, if there is one. */
function showRow(list: Element, place: Span | undefined): void {
  if (!place) return;
  const { scrollTop, clientHeight } = list;
  if (place.top < scrollTop || place.bottom - place.top > clientHeight) list.scrollTop = place.top;
  else if (place.bottom > scrollTop + clientHeight) list.scrollTop = place.bottom - clientHeight;
}
