import { describe, expect, it } from "vitest";
import { modeOctal, modeString, parseOctal } from "./permissions";

describe("permission bits", () => {
  it("shows modes like ls", () => {
    expect(modeString(0o755)).toBe("rwxr-xr-x");
    expect(modeString(0o644)).toBe("rw-r--r--");
    expect(modeString(0o100600)).toBe("rw-------"); // file type bits ignored
    expect(modeString(0o4755)).toBe("rwsr-xr-x");
    expect(modeString(0o2750)).toBe("rwxr-s---");
    expect(modeString(0o1777)).toBe("rwxrwxrwt");
    expect(modeString(0o1776)).toBe("rwxrwxrwT");
  });

  it("writes and reads octal", () => {
    expect(modeOctal(0o644)).toBe("644");
    expect(modeOctal(0o40755)).toBe("755");
    expect(modeOctal(0o4755)).toBe("4755");
    expect(parseOctal(" 755 ")).toBe(0o755);
    expect(parseOctal("0644")).toBe(0o644);
    for (const bad of ["", "8", "75", "77777", "rwx", "-1"]) expect(parseOctal(bad)).toBeNull();
  });
});
