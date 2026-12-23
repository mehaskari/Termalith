import { describe, expect, it } from "vitest";
import { autoLoginProblem, currentSystem, desktopHint, x11Hint } from "./sessionHints";

const client = { name: "Windows App", asksPasswordFirst: false };

describe("desktopHint", () => {
  it("follows the setting that shows desktops inside Termalith", () => {
    expect(desktopHint("rdp", client, true)).toContain("inside Termalith");
    expect(desktopHint("rdp", client, true)).not.toContain("external window");
    expect(desktopHint("rdp", client, false)).toContain("Windows App (external window)");
  });
  it("says that a session without a client opens inside Termalith", () => {
    expect(desktopHint("vnc", null, false)).toMatch(/^No VNC client is installed, so this session opens inside/);
  });
  it("mentions the password only where Termalith asks for it", () => {
    expect(desktopHint("rdp", { ...client, asksPasswordFirst: true }, false)).toContain("asked for the password");
  });
});

describe("autoLoginProblem", () => {
  const form = { protocol: "telnet" as const, telnetLogin: true, username: "", credentialId: "" };
  it("accepts the session's own user name or a credential", () => {
    expect(autoLoginProblem(form)).toContain("choose a credential");
    expect(autoLoginProblem({ ...form, username: "admin" })).toBeNull();
    expect(autoLoginProblem({ ...form, credentialId: "cred-1" })).toBeNull();
  });
  it("only concerns Telnet with the option on", () => {
    expect(autoLoginProblem({ ...form, telnetLogin: false })).toBeNull();
    expect(autoLoginProblem({ ...form, protocol: "ssh" })).toBeNull();
  });
});

describe("x11Hint", () => {
  it("names the X server of each system and what it needs", () => {
    expect(x11Hint("windows")).toContain("built-in X server (needs Windows 11");
    expect(x11Hint("mac")).toContain("XQuartz");
    expect(x11Hint("other")).not.toContain("install");
  });
  it("knows the system from the platform string", () => {
    expect(currentSystem("Win32")).toBe("windows");
    expect(currentSystem("MacIntel")).toBe("mac");
    expect(currentSystem("Linux x86_64")).toBe("other");
  });
});
