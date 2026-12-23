/**
 * Shares the few GPU contexts a page may have among all terminals. Browsers
 * allow about 16 and take the oldest away without asking, which left early
 * terminals blank for seconds and slow from then on. Here only terminals on
 * screen, and the ones used last, hold a context; the others give theirs
 * back and get a new one when they are shown again.
 */
export interface GpuUser {
  /** Starts drawing with the GPU; false when that is not possible. */
  attach: () => boolean;
  /** Goes back to plain drawing and frees the context. */
  detach: () => void;
}

export class GpuPool {
  /** Terminals holding a context, the one shown last at the end. */
  private readonly holders = new Map<GpuUser, { visible: boolean }>();

  /**
   * @param keep contexts kept in all, hidden terminals included
   * @param limit contexts for terminals on screen together; more draw plainly
   */
  constructor(
    private readonly keep = 6,
    private readonly limit = 12,
  ) {}

  /** The terminal is on screen now. */
  show(user: GpuUser): void {
    const held = this.holders.delete(user);
    if (!held) {
      this.free(this.keep - 1);
      if (this.holders.size >= this.limit || !user.attach()) return;
    }
    this.holders.set(user, { visible: true });
  }

  /** The terminal is hidden; it keeps its context while there is room. */
  hide(user: GpuUser): void {
    const state = this.holders.get(user);
    if (!state) return;
    state.visible = false;
    this.free(this.keep);
  }

  /** The browser took the context, or the terminal closes. */
  remove(user: GpuUser): void {
    if (this.holders.delete(user)) user.detach();
  }

  /** Takes contexts from hidden terminals, the one unused longest first, until `max` are held. */
  private free(max: number): void {
    for (const [user, state] of [...this.holders]) {
      if (this.holders.size <= max) return;
      if (!state.visible) this.remove(user);
    }
  }
}

/** The pool of this window. */
export const gpuPool = new GpuPool();
