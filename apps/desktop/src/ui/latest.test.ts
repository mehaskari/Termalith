import { describe, expect, it } from "vitest";
import { Latest } from "./latest";

describe("folder listings", () => {
  it("only the last folder asked for counts, whatever answers last", () => {
    const loads = new Latest();
    const a = loads.start();
    const b = loads.start();
    expect(a()).toBe(false);
    expect(b()).toBe(true);
  });

  it("a refresh in the background never replaces a folder being opened", () => {
    const loads = new Latest();
    const refresh = loads.join();
    expect(refresh()).toBe(true);
    const open = loads.start();
    expect(refresh()).toBe(false);
    loads.join();
    expect(open()).toBe(true);
  });
});
