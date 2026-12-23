import { describe, expect, it } from "vitest";
import { GpuPool, type GpuUser } from "./gpuPool";

function terminal(works = true) {
  const t = { on: false, attaches: 0 };
  const user: GpuUser = {
    attach: () => {
      t.attaches++;
      t.on = works;
      return works;
    },
    detach: () => {
      t.on = false;
    },
  };
  return Object.assign(t, { user });
}
const holding = (list: { on: boolean }[]) => list.flatMap((t, i) => (t.on ? [i] : []));

describe("GPU contexts", () => {
  it("stay with the terminals shown last", () => {
    const pool = new GpuPool(3, 5);
    const tabs = Array.from({ length: 6 }, () => terminal());
    for (const t of tabs) {
      pool.show(t.user);
      pool.hide(t.user);
    }
    expect(holding(tabs)).toEqual([3, 4, 5]);
    // Back to the first: it gets one again, the longest unused gives its up.
    pool.show(tabs[0]!.user);
    expect(holding(tabs)).toEqual([0, 4, 5]);
    pool.hide(tabs[0]!.user);
    pool.show(tabs[4]!.user);
    expect(tabs[4]!.attaches).toBe(1);
  });

  it("are never taken from a terminal on screen, and have a limit", () => {
    const pool = new GpuPool(2, 4);
    const panes = Array.from({ length: 6 }, () => terminal());
    for (const p of panes) pool.show(p.user);
    expect(holding(panes)).toEqual([0, 1, 2, 3]);
    for (const p of panes) pool.hide(p.user);
    expect(holding(panes)).toEqual([2, 3]);
  });

  it("can be lost and taken again", () => {
    const pool = new GpuPool(2, 4);
    const t = terminal();
    pool.show(t.user);
    pool.remove(t.user);
    expect(t.on).toBe(false);
    pool.show(t.user);
    expect(t.on).toBe(true);
  });

  it("are not counted where the GPU does not work", () => {
    const pool = new GpuPool(1, 1);
    const broken = terminal(false);
    const good = terminal();
    pool.show(broken.user);
    pool.show(good.user);
    expect(good.on).toBe(true);
  });
});
