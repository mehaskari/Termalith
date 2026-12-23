/**
 * Keeps answers in the order of the questions: opening folder B while the
 * listing of A is still under way must not end in A when A answers last.
 */
export class Latest {
  private turn = 0;

  /** Starts a request that replaces all earlier ones; the result says whether it still counts. */
  start(): () => boolean {
    const mine = ++this.turn;
    return () => mine === this.turn;
  }

  /** A request in the background: it replaces nothing, and counts until something starts. */
  join(): () => boolean {
    const mine = this.turn;
    return () => mine === this.turn;
  }
}
