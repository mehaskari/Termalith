import { describe, expect, it } from "vitest";
import type { SharedSource } from "../terminal/api";
import { needsAnswer, sensitiveSettings } from "./SharedSettingsDialog";

const none = { commands: 0, agent: 0, x11: 0, legacy: 0 };
const source = (over: Partial<SharedSource>): SharedSource => ({
  id: "a",
  label: "Team",
  location: "https://example.com/s.json",
  syncedAt: 1,
  lastError: null,
  sessions: 3,
  allowed: null,
  sensitive: none,
  ...over,
});

describe("settings of a shared file", () => {
  it("names each kind with its number of sessions", () => {
    expect(sensitiveSettings(source({}))).toEqual([]);
    expect(sensitiveSettings(source({ sensitive: { commands: 2, agent: 1, x11: 1, legacy: 3 } }))).toEqual([
      "a command after login (2 sessions)",
      "SSH agent forwarding (1 session)",
      "X11 forwarding (1 session)",
      "old SSH algorithms (3 sessions)",
    ]);
  });

  it("asks only once, and only when there is something to allow", () => {
    const asks = { ...none, agent: 1 };
    expect(needsAnswer(source({}))).toBe(false);
    expect(needsAnswer(source({ sensitive: asks }))).toBe(true);
    expect(needsAnswer(source({ sensitive: asks, allowed: true }))).toBe(false);
    expect(needsAnswer(source({ sensitive: asks, allowed: false }))).toBe(false);
  });
});
