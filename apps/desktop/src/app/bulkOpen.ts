/** Opening more sessions than this at once asks first. */
export const OPEN_WITHOUT_ASKING = 10;

/**
 * Whether to ask before opening `count` sessions together (a folder, a
 * selection, `--folder`): each one is a login on a server, and a folder can
 * hold thousands.
 */
export function asksBeforeOpening(count: number): boolean {
  return count > OPEN_WITHOUT_ASKING;
}
