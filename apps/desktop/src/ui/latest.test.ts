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
    loads.show("/a");
    const refresh = loads.refresh("/a");
    expect(refresh()).toBe(true);
    const open = loads.start();
    expect(refresh()).toBe(false);
    loads.refresh("/a");
    expect(open()).toBe(true);
  });

  it("a refresh begun while another folder loads is not shown there", () => {
    const loads = new Latest();
    loads.show("/a");
    const open = loads.start();
    const refresh = loads.refresh("/a");
    expect(refresh()).toBe(true);
    expect(open()).toBe(true);
    loads.show("/b");
    expect(refresh()).toBe(false);
  });
});
