import { describe, expect, it } from "vitest";
import type { ImportCandidate, SshConfigReport } from "../terminal/api";
import { importNotes, importSummary } from "./ImportDialog";

const report = (patch: Partial<SshConfigReport>): SshConfigReport => ({
  created: [],
  skipped: [],
  unresolvedJumps: [],
  notImported: [],
  ...patch,
});
const host = (alias: string, ...warnings: string[]) => ({ alias, warnings, jumpAlias: null }) as unknown as ImportCandidate;

describe("OpenSSH config import result", () => {
  it("lists what the backend left out", () => {
    expect(importNotes(report({ created: ["a"], notImported: ["b: no address"] }), [host("a")])).toEqual(["b: no address"]);
  });

  it("lists the warnings of the hosts that came in, a shared one once", () => {
    const candidates = [host("a", "Match ignored", "port"), host("b", "Match ignored"), host("c", "not chosen"), host("d")];
    expect(importNotes(report({ created: ["a", "b", "d"] }), candidates)).toEqual(["a, b: Match ignored", "a: port"]);
    expect(importNotes(report({ created: ["d"] }), candidates)).toEqual([]);
  });

  it("stays short with thousands of hosts", () => {
    const names = Array.from({ length: 2000 }, (_, i) => `h${i}`);
    expect(importNotes(report({ created: names }), names.map((n) => host(n, "Match ignored")))).toEqual([
      "h0, h1, h2, h3, h4 and 1995 more: Match ignored",
    ]);
    expect(importSummary(report({ created: ["a"], skipped: names }))).toBe(
      "Imported 1 session; skipped 2000 that already exist (h0, h1, h2, h3, h4 and 1995 more).",
    );
  });
});
