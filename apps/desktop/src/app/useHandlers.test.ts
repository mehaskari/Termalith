import { describe, expect, it } from "vitest";
import { stableHandlers } from "./useHandlers";

describe("stable handlers", () => {
  it("keep their identity but run the newest version, result included", async () => {
    const latest = { current: { add: (n: number) => n + 1, save: async () => "old" } };
    const h = stableHandlers(latest);
    const { add } = h;
    expect(add(1)).toBe(2);
    latest.current = { add: (n) => n + 10, save: () => Promise.reject(new Error("taken")) };
    expect(h.add).toBe(add);
    expect(add(1)).toBe(11);
    // Callers wait for rejections (a folder name that is taken).
    await expect(h.save()).rejects.toThrow("taken");
  });
});
