import { describe, expect, it } from "vitest";
import type { SessionRecord } from "../terminal/api";
import { applyBulk } from "./BulkEditDialog";
import { withSessionDefaults } from "./sessionList";

function rec(patch: Partial<SessionRecord> = {}): SessionRecord {
  return {
    ...withSessionDefaults({ name: "sw1", host: "10.0.0.1", port: 22, username: "root", auth: { kind: "password" }, folder: "Lab" }),
    id: "ses-sw1",
    hasSavedSecret: true,
    favorite: true,
    updatedAt: 5,
    shared: null,
    position: null,
    tags: ["core"],
    ...patch,
  };
}

describe("applyBulk", () => {
  it("changes only the chosen fields and drops record-only fields", () => {
    const input = applyBulk(rec(), { username: "netops", folder: "" });
    expect(input).toMatchObject({ username: "netops", folder: null, port: 22, host: "10.0.0.1", tags: ["core"] });
    expect(input).not.toHaveProperty("id");
    expect(input).not.toHaveProperty("hasSavedSecret");
    expect(input).not.toHaveProperty("shared");
  });

  it("adds tags without duplicates and sets a credential where it applies", () => {
    const credentialId = "cred-000000000000000000000001";
    expect(applyBulk(rec(), { addTags: ["Core", "edge"], credentialId }).tags).toEqual(["core", "edge"]);
    expect(applyBulk(rec(), { credentialId }).credentialId).toBe(credentialId);
    expect(applyBulk(rec({ mosh: true }), { credentialId }).credentialId).toBeNull();
    expect(applyBulk(rec({ protocol: "telnet" }), { credentialId }).credentialId).toBeNull();
    expect(applyBulk(rec({ credentialId }), { credentialId: "" }).credentialId).toBeNull();
  });
});
