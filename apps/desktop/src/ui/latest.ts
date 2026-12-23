/**
 * Keeps answers in the order of the questions: opening folder B while the
 * listing of A is still under way must not end in A when A answers last.
 */
export class Latest {
  private turn = 0;
  private shown: string | null = null;

  /** Starts a request that replaces all earlier ones; the result says whether it still counts. */
  start(): () => boolean {
    const mine = ++this.turn;
    return () => mine === this.turn;
  }

  /** The folder now shown. */
  show(folder: string): void {
    this.shown = folder;
  }

  isShown(folder: string): boolean {
    return this.shown === folder;
  }

  /**
   * A refresh of `folder` in the background: it replaces nothing, and counts
   * only while that folder is shown and no other was asked for since.
   */
  refresh(folder: string): () => boolean {
    const mine = this.turn;
    return () => mine === this.turn && this.shown === folder;
  }
}
