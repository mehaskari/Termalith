import { describe, expect, it } from "vitest";
import { AckBatcher, InputQueue, MAX_INPUT_UNITS, chunkInput } from "./flow";

describe("chunkInput", () => {
  it("returns small input as one chunk", () => {
    expect(chunkInput("ls -la\r")).toEqual(["ls -la\r"]);
  });

  it("returns nothing for empty input", () => {
    expect(chunkInput("")).toEqual([]);
  });

  it("splits at the limit and preserves content", () => {
    const data = "a".repeat(MAX_INPUT_UNITS * 2 + 5);
    const chunks = chunkInput(data);
    expect(chunks.map((c) => c.length)).toEqual([MAX_INPUT_UNITS, MAX_INPUT_UNITS, 5]);
    expect(chunks.join("")).toBe(data);
  });

  it("never splits a surrogate pair", () => {
    const data = "ab😀cd"; // 😀 is two UTF-16 units at index 2..3
    const chunks = chunkInput(data, 3);
    expect(chunks).toEqual(["ab", "😀c", "d"]);
    for (const c of chunks) expect(c.isWellFormed()).toBe(true);
  });

  it("keeps every chunk under 64 KiB of UTF-8", () => {
    const data = "ش".repeat(MAX_INPUT_UNITS + 10) + "😀".repeat(MAX_INPUT_UNITS);
    for (const c of chunkInput(data)) {
      expect(new TextEncoder().encode(c).length).toBeLessThanOrEqual(64 * 1024);
    }
  });
});

describe("AckBatcher", () => {
  function setup() {
    const sent: Array<[number, number]> = [];
    const tasks: Array<() => void> = [];
    const batcher = new AckBatcher<number>(
      (id, bytes) => sent.push([id, bytes]),
      (fn) => tasks.push(fn),
    );
    const flush = () => tasks.splice(0).forEach((t) => t());
    return { batcher, sent, flush };
  }

  it("holds bytes until the id is known, then sends them", () => {
    const { batcher, sent, flush } = setup();
    batcher.add(100);
    batcher.add(50);
    flush();
    expect(sent).toEqual([]);
    batcher.setId(7);
    flush();
    expect(sent).toEqual([[7, 150]]);
  });

  it("coalesces adds within one scheduled flush", () => {
    const { batcher, sent, flush } = setup();
    batcher.setId(1);
    batcher.add(10);
    batcher.add(20);
    batcher.add(30);
    flush();
    expect(sent).toEqual([[1, 60]]);
    batcher.add(5);
    flush();
    expect(sent).toEqual([
      [1, 60],
      [1, 5],
    ]);
  });
});

describe("InputQueue", () => {
  /** Writes that finish only when told to. */
  function slowWriter() {
    const sent: string[] = [];
    const finish: Array<() => void> = [];
    const errors: unknown[] = [];
    const queue = new InputQueue(
      (data) => {
        sent.push(data);
        return new Promise((resolve) => finish.push(resolve));
      },
      (e) => errors.push(e),
    );
    return { queue, sent, finish, errors };
  }
  const tick = () => new Promise((r) => setTimeout(r, 0));

  it("sends the first key at once and merges what is typed meanwhile", async () => {
    const { queue, sent, finish } = slowWriter();
    let done: Promise<void> = Promise.resolve();
    for (const key of "show ver\r") done = queue.push(key);
    expect(sent).toEqual(["s"]);
    finish.shift()?.();
    await tick();
    expect(sent).toEqual(["s", "how ver\r"]);
    finish.shift()?.();
    await done;
    void queue.push("x");
    expect(sent).toEqual(["s", "how ver\r", "x"]);
  });

  it("never leaves a key behind when it arrives as the last write ends", async () => {
    for (let gap = 0; gap < 8; gap++) {
      const sent: string[] = [];
      const queue = new InputQueue(async (data) => void sent.push(data), () => {});
      void queue.push("");
      void queue.push("a");
      for (let i = 0; i < gap; i++) await Promise.resolve();
      void queue.push("b");
      await tick();
      expect(sent.join("")).toBe("ab");
    }
  });

  it("splits a large paste and keeps later keys behind it", async () => {
    const sent: string[] = [];
    const queue = new InputQueue(async (data) => void sent.push(data), () => {});
    const paste = "a".repeat(MAX_INPUT_UNITS + 5);
    void queue.push(paste);
    await queue.push("b");
    expect(sent.map((s) => s.length)).toEqual([MAX_INPUT_UNITS, 5, 1]);
    expect(sent.join("")).toBe(`${paste}b`);
  });

  it("continues after a failed write", async () => {
    const errors: unknown[] = [];
    const sent: string[] = [];
    const queue = new InputQueue(
      async (data) => {
        if (data === "1") throw new Error("boom");
        sent.push(data);
      },
      (e) => errors.push(e),
    );
    void queue.push("1");
    await queue.push("2");
    expect(errors).toHaveLength(1);
    expect(sent).toEqual(["2"]);
  });
});
