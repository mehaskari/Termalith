// Keyboard handling shared by the app's floating menus (WAI-ARIA menu
// pattern, simplified): arrows, Home and End move between enabled items and
// wrap; Esc and Tab close the menu.

/** Focuses the first enabled item of `menu`. */
export function focusFirstItem(menu: HTMLElement | null): void {
  menu?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
}

/** Index to focus after `key`, or null if the key is not a move key. */
export function nextIndex(key: string, current: number, count: number): number | null {
  if (count === 0) return null;
  const to: Record<string, number> = { ArrowDown: current + 1, ArrowUp: current - 1, Home: 0, End: count - 1 };
  const i = to[key];
  return i === undefined ? null : (i + count) % count;
}

/**
 * Index to choose after `key` in a radio group drawn at `places` (one row,
 * one column or a grid); null if the key does not move. Left and right wrap
 * through all choices; up and down go to the nearest one in the next row,
 * or step like left and right when there is only one row.
 */
export function radioIndex(key: string, current: number, places: Array<{ top: number; left: number }>): number | null {
  const count = places.length;
  const forward = key === "ArrowRight" || key === "ArrowDown";
  if (count === 0 || !(forward || key === "ArrowLeft" || key === "ArrowUp")) return null;
  const at = Math.max(0, current);
  const here = places[at];
  const vertical = key === "ArrowDown" || key === "ArrowUp";
  if (!vertical || !here || places.every((p) => p.top === here.top)) return (at + (forward ? 1 : -1) + count) % count;
  const rows = places.map((p) => p.top).filter((top) => (forward ? top > here.top : top < here.top));
  if (rows.length === 0) return at;
  const row = forward ? Math.min(...rows) : Math.max(...rows);
  let best = at;
  let distance = Infinity;
  places.forEach((p, i) => {
    const d = Math.abs(p.left - here.left);
    if (p.top === row && d < distance) [best, distance] = [i, d];
  });
  return best;
}

/**
 * onKeyDown for buttons with role="radio" in one radio group: arrow keys
 * move and choose, as with native radio buttons. Give the chosen one
 * tabIndex 0 and the others -1, so the group is a single Tab stop.
 */
export function radioKeyDown(e: React.KeyboardEvent<HTMLElement>): void {
  const items = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]:not(:disabled)')];
  const places = items.map((x) => ({ top: x.offsetTop, left: x.offsetLeft }));
  const i = radioIndex(e.key, items.indexOf(document.activeElement as HTMLElement), places);
  if (i === null) return;
  e.preventDefault();
  items[i]?.focus();
  items[i]?.click();
}

/**
 * Where a menu opens for a click: at the pointer, or below the button when
 * it was pressed with the keyboard, as such a click is at 0,0.
 */
export function menuPoint(
  e: Pick<React.MouseEvent, "type" | "detail" | "clientX" | "clientY"> & {
    currentTarget: { getBoundingClientRect: () => { left: number; bottom: number } };
  },
): { x: number; y: number } {
  if (e.type !== "click" || e.detail > 0) return { x: e.clientX, y: e.clientY };
  const r = e.currentTarget.getBoundingClientRect();
  return { x: r.left, y: r.bottom };
}

/** onKeyDown for a menu element. */
export function menuKeyDown(e: React.KeyboardEvent<HTMLElement>, close: () => void): void {
  const items = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
  const i = nextIndex(e.key, items.indexOf(document.activeElement as HTMLButtonElement), items.length);
  if (i !== null) {
    e.preventDefault();
    items[i]?.focus();
  } else if (e.key === "Escape" || e.key === "Tab") {
    e.preventDefault();
    close();
  }
}
