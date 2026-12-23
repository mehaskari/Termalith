// Client side of terminal flow control and input ordering. Pure logic so it
// can be unit-tested without Tauri or a DOM.

/** Largest input string sent per IPC call, in UTF-16 code units. At most 3
 * UTF-8 bytes per unit keeps each chunk under the backend's 64 KiB limit. */
export const MAX_INPUT_UNITS = 16 * 1024;

/** Splits user input into IPC-sized chunks without separating surrogate
 * pairs. */
export function chunkInput(data: string, maxUnits = MAX_INPUT_UNITS): string[] {
  if (maxUnits < 2) throw new RangeError("maxUnits must be at least 2");
  const chunks: string[] = [];
  let start = 0;
  while (start < data.length) {
    let end = Math.min(start + maxUnits, data.length);
    if (end < data.length && isHighSurrogate(data.charCodeAt(end - 1))) end -= 1;
    chunks.push(data.slice(start, end));
    start = end;
  }
  return chunks;
}

function isHighSurrogate(unit: number): boolean {
  return unit >= 0xd800 && unit <= 0xdbff;
}

/**
 * Accumulates rendered-byte counts and reports them to the backend. Bytes
 * rendered before the terminal id is known are held, not dropped; losing
 * them would leave the backend's in-flight window permanently short.
 */
export class AckBatcher<Id> {
  private id: Id | null = null;
  private pending = 0;
  private scheduled = false;

  constructor(
    private readonly send: (id: Id, bytes: number) => void,
    // Wrapped: WebKit throws if queueMicrotask is called unbound.
    private readonly schedule: (fn: () => void) => void = (fn) => queueMicrotask(fn),
  ) {}

  setId(id: Id): void {
    this.id = id;
    this.kick();
  }

  add(bytes: number): void {
    this.pending += bytes;
    this.kick();
  }

  private kick(): void {
    if (this.id === null || this.pending === 0 || this.scheduled) return;
    this.scheduled = true;
    this.schedule(() => {
      this.scheduled = false;
      if (this.id === null || this.pending === 0) return;
      const bytes = this.pending;
      this.pending = 0;
      this.send(this.id, bytes);
    });
  }
}

/**
 * Sends typed input in order, one write at a time. What is typed while a
 * write is under way goes out together in the next one, so a slow
 * connection never builds up a queue of single key presses. A failed write
 * is reported and does not stop later input.
 */
export class InputQueue {
  private pending = "";
  private running: Promise<void> | null = null;

  constructor(
    private readonly send: (data: string) => Promise<void>,
    private readonly onError: (e: unknown) => void,
  ) {}

  /** Resolves once everything typed so far was sent (or reported). */
  push(data: string): Promise<void> {
    if (!data) return this.running ?? Promise.resolve();
    this.pending += data;
    this.running ??= this.drain();
    return this.running;
  }

  private async drain(): Promise<void> {
    while (this.pending) {
      const batch = this.pending;
      this.pending = "";
      for (const chunk of chunkInput(batch)) {
        try {
          await this.send(chunk);
        } catch (e) {
          this.onError(e);
        }
      }
    }
    // Cleared in the same step that found nothing left, so input arriving
    // right after starts a new run instead of waiting for the next key.
    this.running = null;
  }
}
