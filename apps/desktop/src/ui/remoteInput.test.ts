import { describe, expect, it } from "vitest";
import type { EmbeddedInput } from "../terminal/api";
import { MAX_EVENTS, RemoteInput, WheelNotches } from "./remoteInput";

/** A backend that answers when told to. */
function backend() {
  const calls: EmbeddedInput[][] = [];
  let answer: (() => void) | null = null;
  const input = new RemoteInput((events) => {
    calls.push(events);
    return new Promise((resolve) => (answer = resolve));
  });
  const reply = async () => {
    answer?.();
    await new Promise((r) => setTimeout(r));
  };
  return { calls, input, reply };
}
const key = (scancode: number, down = true): EmbeddedInput => ({ kind: "key", scancode, down });
const move = (x: number): EmbeddedInput => ({ kind: "move", x, y: 0 });

describe("remote desktop input", () => {
  it("sends the first event at once and one call at a time", async () => {
    const { calls, input, reply } = backend();
    input.push(key(1));
    expect(calls).toEqual([[key(1)]]);
    input.push(key(1, false));
    input.push({ kind: "releaseAll" });
    expect(calls).toHaveLength(1);
    await reply();
    expect(calls[1]).toEqual([key(1, false), { kind: "releaseAll" }]);
  });

  it("keeps only the last of several moves, but never moves one past a click", async () => {
    const { calls, input, reply } = backend();
    const down: EmbeddedInput = { kind: "button", button: 0, down: true };
    for (const e of [move(0), move(1), move(2), down, move(3), move(4)]) input.push(e);
    await reply();
    expect(calls[1]).toEqual([move(2), down, move(4)]);
  });

  it("sends everything, in calls the backend accepts", async () => {
    const { calls, input, reply } = backend();
    for (let i = 0; i <= MAX_EVENTS + 10; i++) input.push(key(i));
    await reply();
    await reply();
    await reply();
    expect(calls.map((c) => c.length)).toEqual([1, MAX_EVENTS, 10]);
    expect(calls.flat()).toEqual(Array.from({ length: MAX_EVENTS + 11 }, (_, i) => key(i)));
  });

  it("goes on after a failed call and drops input without a connection", async () => {
    let mode: "fail" | "none" | "ok" = "fail";
    const sent: EmbeddedInput[] = [];
    const input = new RemoteInput((events) => {
      if (mode === "none") return null;
      if (mode === "fail") return Promise.reject(new Error("gone"));
      sent.push(...events);
      return Promise.resolve();
    });
    const settle = () => new Promise((r) => setTimeout(r));
    input.push(key(1));
    await settle();
    mode = "none";
    input.push(key(2));
    await settle();
    mode = "ok";
    input.push(key(3));
    expect(sent).toEqual([key(3)]);
  });
});

describe("remote desktop wheel", () => {
  const wheel = (deltaY: number, timeStamp: number, deltaMode = 0) => ({ deltaX: 0, deltaY, deltaMode, timeStamp });
  const count = (events: ReturnType<typeof wheel>[]) => {
    const w = new WheelNotches();
    return events.filter((e) => w.add(e) !== null).length;
  };

  it("is one notch per event of a mouse wheel, slow or fast", () => {
    expect(count([0, 1, 2, 3].map((i) => wheel(100, i * 30)))).toBe(4);
    expect(count([0, 1, 2, 3].map((i) => wheel(4, i * 300)))).toBe(4);
    expect(count([0, 1, 2, 3].map((i) => wheel(3, i * 30, 1)))).toBe(4);
  });

  it("adds a trackpad's small steps up", () => {
    // 60 events of 5 px: the first at once, then one per 50 px.
    expect(count(Array.from({ length: 60 }, (_, i) => wheel(5, i * 8)))).toBe(6);
  });

  it("follows a change of direction at once", () => {
    const w = new WheelNotches();
    expect(w.add(wheel(5, 0))).toEqual({ kind: "wheel", vertical: true, units: -120 });
    expect(w.add(wheel(5, 8))).toBeNull();
    expect(w.add(wheel(-5, 16))).toEqual({ kind: "wheel", vertical: true, units: 120 });
  });
});
