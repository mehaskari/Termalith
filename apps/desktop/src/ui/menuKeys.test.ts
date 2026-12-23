import { describe, expect, it } from "vitest";
import { menuPoint, nextIndex, radioIndex } from "./menuKeys";

describe("nextIndex", () => {
  it("moves and wraps", () => {
    expect(nextIndex("ArrowDown", 0, 3)).toBe(1);
    expect(nextIndex("ArrowDown", 2, 3)).toBe(0);
    expect(nextIndex("ArrowUp", 0, 3)).toBe(2);
    expect(nextIndex("Home", 2, 3)).toBe(0);
    expect(nextIndex("End", 0, 3)).toBe(2);
  });
  it("starts from the top when nothing is focused", () => {
    expect(nextIndex("ArrowDown", -1, 3)).toBe(0);
  });
  it("ignores other keys and empty menus", () => {
    expect(nextIndex("a", 0, 3)).toBeNull();
    expect(nextIndex("ArrowDown", 0, 0)).toBeNull();
  });
});

describe("radioIndex", () => {
  const row = [0, 50, 100].map((left) => ({ top: 0, left }));
  // Two rows of three and a short last row.
  const grid = [0, 1, 2, 3, 4, 5, 6].map((i) => ({ top: Math.floor(i / 3) * 40, left: (i % 3) * 50 }));

  it("wraps through one row with any arrow", () => {
    expect(radioIndex("ArrowRight", 2, row)).toBe(0);
    expect(radioIndex("ArrowLeft", 0, row)).toBe(2);
    expect(radioIndex("ArrowDown", 0, row)).toBe(1);
    expect(radioIndex("ArrowUp", 0, row)).toBe(2);
  });
  it("moves between rows of a grid and stops at the edges", () => {
    expect(radioIndex("ArrowDown", 1, grid)).toBe(4);
    expect(radioIndex("ArrowUp", 4, grid)).toBe(1);
    expect(radioIndex("ArrowUp", 1, grid)).toBe(1);
    expect(radioIndex("ArrowDown", 6, grid)).toBe(6);
  });
  it("takes the nearest choice in a shorter row", () => {
    expect(radioIndex("ArrowDown", 5, grid)).toBe(6);
  });
  it("ignores other keys and empty groups", () => {
    expect(radioIndex("Enter", 0, row)).toBeNull();
    expect(radioIndex("ArrowRight", 0, [])).toBeNull();
  });
});

describe("menuPoint", () => {
  const button = { getBoundingClientRect: () => ({ left: 40, bottom: 90 }) };
  const at = (type: string, detail: number, clientX: number, clientY: number) =>
    menuPoint({ type, detail, clientX, clientY, currentTarget: button });

  it("follows the pointer, but goes below a button pressed with the keyboard", () => {
    expect(at("click", 1, 50, 80)).toEqual({ x: 50, y: 80 });
    expect(at("contextmenu", 0, 50, 80)).toEqual({ x: 50, y: 80 });
    expect(at("click", 0, 0, 0)).toEqual({ x: 40, y: 90 });
  });
});
