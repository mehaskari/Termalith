// Keyboard and mouse on their way to a remote desktop. Pure logic, so it can
// be tested without a canvas.
import type { EmbeddedInput } from "../terminal/api";

/** Most events the backend takes in one call. */
export const MAX_EVENTS = 256;

/**
 * Sends input in order, one call at a time. What happens during a call goes
 * out in the next one, where only the last of several pointer moves in a row
 * is kept. Nothing waits for a drawn frame: those stop while the window is
 * hidden, and a key released then would stay down on the remote computer.
 */
export class RemoteInput {
  private queue: EmbeddedInput[] = [];
  private busy = false;

  /** `send` returns null while there is no connection; the events are dropped. */
  constructor(private readonly send: (events: EmbeddedInput[]) => Promise<void> | null) {}

  push(e: EmbeddedInput): void {
    if (e.kind === "move" && this.queue.at(-1)?.kind === "move") this.queue.pop();
    this.queue.push(e);
    if (!this.busy) void this.drain();
  }

  private async drain(): Promise<void> {
    this.busy = true;
    while (this.queue.length > 0) {
      try {
        await this.send(this.queue.splice(0, MAX_EVENTS));
      } catch {
        // The desktop is gone; its closed event says so.
      }
    }
    this.busy = false;
  }
}

/** Wheel units the server expects per notch (Windows' WHEEL_DELTA). */
const WHEEL_NOTCH = 120;
/** Distance a trackpad moves for one notch, in pixels. */
const NOTCH_PX = 50;
/** After this pause the next movement scrolls at once. */
const WHEEL_PAUSE_MS = 200;

/**
 * Turns wheel events into notches. A mouse wheel sends one event per notch,
 * a trackpad dozens of small ones per second, which add up to notches here.
 */
export class WheelNotches {
  private sum = 0;
  private last = Number.NEGATIVE_INFINITY;
  private axis: string | null = null;

  /** The event to send, or null while the movement is less than a notch. */
  add(e: { deltaX: number; deltaY: number; deltaMode: number; timeStamp: number }): EmbeddedInput | null {
    const vertical = Math.abs(e.deltaY) >= Math.abs(e.deltaX);
    const delta = (vertical ? e.deltaY : e.deltaX) * (e.deltaMode === 0 ? 1 : NOTCH_PX);
    if (delta === 0) return null;
    const axis = `${vertical} ${delta > 0}`;
    const fresh = axis !== this.axis || e.timeStamp - this.last > WHEEL_PAUSE_MS;
    this.axis = axis;
    this.last = e.timeStamp;
    this.sum = fresh ? 0 : this.sum + Math.abs(delta);
    if (!fresh && this.sum < NOTCH_PX) return null;
    this.sum %= NOTCH_PX;
    // Up and left are positive for the server.
    return { kind: "wheel", vertical, units: delta < 0 ? WHEEL_NOTCH : -WHEEL_NOTCH };
  }
}
