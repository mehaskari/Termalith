import { describe, expect, it } from "vitest";
import type { SessionRecord } from "../terminal/api";
import {
  compareSessions,
  copyName,
  sortedByHand,
  orderAfterDrop,
  authLabel,
  emptyForm,
  filterSessions,
  formFromSession,
  groupSessions,
  parseForm,
  parseTags,
  splitTarget,
  allFolderPaths,
  buildTree,
  folderDropPath,
  moveTargets,
  folderPath,
  isInside,
  joinFolder,
  parentFolder,
  allSessions,
  targetLabel,
  withProtocol,
  withSessionDefaults,
} from "./sessionList";

function s(name: string, folder: string | null, host = "10.0.0.1", username = "root"): SessionRecord {
  return {
    ...withSessionDefaults({ name, host, port: 22, username, auth: { kind: "password" }, folder }),
    id: `ses-${name}`,
    hasSavedSecret: false,
    favorite: false,
    updatedAt: 0,
    shared: null,
    position: null,
  };
}

describe("manual order", () => {
  it("puts placed sessions first, in order, then the rest by name", () => {
    const list = [
      { name: "b", position: null },
      { name: "z", position: 1 },
      { name: "a", position: null },
      { name: "y", position: 0 },
    ];
    expect([...list].sort(compareSessions).map((x) => x.name)).toEqual(["y", "z", "a", "b"]);
  });

  it("inserts a dropped session before or after the target", () => {
    expect(orderAfterDrop(["a", "b", "c"], "c", "a", false)).toEqual(["c", "a", "b"]);
    expect(orderAfterDrop(["a", "b", "c"], "a", "c", true)).toEqual(["b", "c", "a"]);
    expect(orderAfterDrop(["a", "b"], "x", "b", false)).toEqual(["a", "x", "b"]);
  });
});

describe("groupSessions", () => {
  it("sorts folders and names case-insensitively, ungrouped last", () => {
    const groups = groupSessions([s("b", null), s("Zeta", "prod"), s("alpha", "Prod"), s("a", null), s("x", "dev")]);
    expect(groups.map((g) => g.folder)).toEqual(["dev", "prod", "Prod", null]);
    expect(groups.at(-1)?.sessions.map((x) => x.name)).toEqual(["a", "b"]);
  });

  it("treats blank folders as ungrouped", () => {
    expect(groupSessions([s("a", "  ")]).map((g) => g.folder)).toEqual([null]);
  });
});

describe("filterSessions", () => {
  const all = [s("web-01", "prod", "web1.example.com", "deploy"), s("db", null, "10.0.0.9", "postgres")];
  it("matches name, host, user, folder and user@host", () => {
    expect(filterSessions(all, "WEB").map((x) => x.name)).toEqual(["web-01"]);
    expect(filterSessions(all, "10.0.0.9").map((x) => x.name)).toEqual(["db"]);
    expect(filterSessions(all, "postgres@10").map((x) => x.name)).toEqual(["db"]);
    expect(filterSessions(all, "prod").map((x) => x.name)).toEqual(["web-01"]);
    expect(filterSessions(all, "  ")).toHaveLength(2);
  });
});

describe("parseForm", () => {
  const base = { ...emptyForm(), name: "web", host: "example.com", username: "me" };

  it("accepts a valid password session", () => {
    const r = parseForm(base, { requireName: true });
    expect(r).toEqual({
      ok: true,
      value: { name: "web", host: "example.com", port: 22, username: "me", auth: { kind: "password" }, folder: null, jumpVia: null, protocol: "ssh", domain: null, tags: [], forwardAgent: false, x11Forward: false, startupCommand: null, filesOnly: false, mosh: false, appearance: null, icon: null, s3: null, legacySsh: false, telnetLogin: false, implicitTls: false, credentialId: null, serial: null, keepaliveSeconds: null, direct: false },
    });
  });

  it("lets a saved SSH session leave the user name empty, not a quick connection", () => {
    const saved = parseForm({ ...base, username: "" }, { requireName: true });
    expect(saved.ok && saved.value.username).toBe("");
    expect(parseForm({ ...base, name: "x", username: "" }, { requireName: false })).toMatchObject({ ok: false, field: "username" });
  });

  it("derives a name for quick connect", () => {
    const r = parseForm({ ...base, name: "" }, { requireName: false });
    expect(r.ok && r.value.name).toBe("me@example.com");
    expect(parseForm({ ...base, name: "" }, { requireName: true }).ok).toBe(false);
  });

  it.each([
    [{ host: "" }, "host"],
    [{ host: "a b" }, "host"],
    [{ host: "-oProxyCommand=x" }, "host"],
    [{ port: "0" }, "port"],
    [{ port: "70000" }, "port"],
    [{ port: "22.5" }, "port"],
    [{ authKind: "keyFile" as const, keyPath: "" }, "keyPath"],
    [{ authKind: "keyFile" as const, keyPath: "id_ed25519" }, "keyPath"],
  ])("rejects %j", (patch, field) => {
    const r = parseForm({ ...base, ...patch }, { requireName: true });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.field).toBe(field);
  });

  it("accepts absolute key paths on Unix and Windows", () => {
    for (const keyPath of ["/home/me/.ssh/id_ed25519", "C:\\Users\\me\\.ssh\\id_ed25519"]) {
      const r = parseForm({ ...base, authKind: "keyFile", keyPath }, { requireName: true });
      expect(r.ok && r.value.auth).toEqual({ kind: "keyFile", path: keyPath });
    }
  });

  it("keeps a credential, except for Mosh and Telnet without automatic login", () => {
    const credentialId = "cred-000000000000000000000001";
    const r = parseForm({ ...base, username: "", credentialId }, { requireName: true });
    expect(r.ok && r.value.credentialId).toBe(credentialId);
    expect(parseForm({ ...base, mosh: true, credentialId }, { requireName: true })).toMatchObject({ value: { credentialId: null } });
    const telnet = { ...withProtocol(base, "telnet"), credentialId };
    expect(parseForm(telnet, { requireName: true })).toMatchObject({ value: { credentialId: null } });
    expect(parseForm({ ...telnet, username: "", telnetLogin: true }, { requireName: true })).toMatchObject({
      value: { credentialId, telnetLogin: true },
    });
  });

  it("parses a serial session and reads it back", () => {
    const f = { ...withProtocol(emptyForm(), "serial"), name: "console", host: " COM3 ", serialBaud: "115200", serialFlow: "hardware" as const };
    const r = parseForm(f, { requireName: true });
    expect(r.ok && r.value).toMatchObject({
      protocol: "serial",
      host: "COM3",
      port: 1,
      username: "",
      serial: { baudRate: 115200, dataBits: 8, parity: "none", stopBits: 1, flowControl: "hardware" },
    });
    expect(parseForm({ ...f, serialBaud: "10" }, { requireName: true })).toMatchObject({ ok: false, field: "serialBaud" });
    expect(parseForm({ ...f, host: "" }, { requireName: true })).toMatchObject({ ok: false, field: "host" });
    if (r.ok) expect(formFromSession(r.value)).toMatchObject({ serialBaud: "115200", serialFlow: "hardware", host: "COM3" });
  });

  it("keeps a per-session keepalive for SSH only, and connect directly", () => {
    const r = parseForm({ ...base, keepalive: "15", direct: true }, { requireName: true });
    expect(r.ok && r.value).toMatchObject({ keepaliveSeconds: 15, direct: true });
    expect(parseForm({ ...base, keepalive: "" }, { requireName: true })).toMatchObject({ value: { keepaliveSeconds: null } });
    const ftp = parseForm({ ...withProtocol(base, "ftp"), keepalive: "15", direct: true }, { requireName: true });
    expect(ftp.ok && ftp.value).toMatchObject({ keepaliveSeconds: null, direct: true });
    if (r.ok) expect(formFromSession(r.value)).toMatchObject({ keepalive: "15", direct: true });
  });

  it("round-trips through formFromSession", () => {
    const rec = s("web", "prod");
    const r = parseForm(formFromSession(rec), { requireName: true });
    expect(r.ok && r.value).toEqual({
      name: rec.name, host: rec.host, port: rec.port, username: rec.username, auth: rec.auth, folder: rec.folder, jumpVia: null, protocol: "ssh", domain: null, tags: [], forwardAgent: false, x11Forward: false, startupCommand: null, filesOnly: false, mosh: false, appearance: null, icon: null, s3: null, legacySsh: false, telnetLogin: false, implicitTls: false, credentialId: null, serial: null, keepaliveSeconds: null, direct: false,
    });
  });
});

describe("targetLabel", () => {
  it("omits the default port", () => {
    expect(targetLabel({ username: "me", host: "h", port: 22, protocol: "ssh" })).toBe("me@h");
    expect(targetLabel({ username: "me", host: "h", port: 2222, protocol: "ssh" })).toBe("me@h:2222");
  });
});

describe("agent auth", () => {
  it("parses and labels agent sessions", () => {
    const r = parseForm({ ...emptyForm(), name: "n", host: "h", username: "u", authKind: "agent" }, { requireName: true });
    expect(r.ok && r.value.auth).toEqual({ kind: "agent" });
    expect(authLabel({ auth: { kind: "agent" }, hasSavedSecret: false, protocol: "ssh" })).toBe("agent");
    expect(authLabel({ auth: { kind: "password" }, hasSavedSecret: true, protocol: "ssh" })).toBe("saved");
    expect(authLabel({ auth: { kind: "password" }, hasSavedSecret: false, protocol: "ssh" })).toBe("");
  });
});

describe("jump host", () => {
  it("round-trips the jump session id", () => {
    const r = parseForm({ ...emptyForm(), name: "n", host: "h", username: "u", jumpVia: "ses-abc" }, { requireName: true });
    expect(r.ok && r.value.jumpVia).toBe("ses-abc");
  });
});

describe("remote desktop sessions", () => {
  it("moves the default port with the protocol and keeps custom ports", () => {
    const f = withProtocol(emptyForm(), "rdp");
    expect(f.port).toBe("3389");
    expect(withProtocol(f, "vnc").port).toBe("5900");
    expect(withProtocol({ ...f, port: "13389" }, "vnc").port).toBe("13389");
  });

  it("parses RDP without a user name, forces password auth, keeps the domain", () => {
    const f = { ...withProtocol(emptyForm(), "rdp"), name: "win", host: "win.local", domain: "CORP", authKind: "agent" as const };
    const r = parseForm(f, { requireName: true });
    expect(r.ok && r.value).toMatchObject({ protocol: "rdp", username: "", auth: { kind: "password" }, domain: "CORP", port: 3389 });
    const vnc = parseForm({ ...f, protocol: "vnc" }, { requireName: true });
    expect(vnc.ok && vnc.value.domain).toBe(null);
  });

  it("rejects option-like user names and labels targets", () => {
    const f = { ...withProtocol(emptyForm(), "rdp"), name: "w", host: "h", username: "/p:x" };
    expect(parseForm(f, { requireName: true })).toMatchObject({ ok: false, field: "username" });
    expect(targetLabel({ username: "", host: "h", port: 3389, protocol: "rdp" })).toBe("h");
    expect(targetLabel({ username: "u", host: "h", port: 5901, protocol: "vnc" })).toBe("u@h:5901");
    expect(authLabel({ auth: { kind: "password" }, hasSavedSecret: false, protocol: "vnc" })).toBe("VNC");
  });
});

describe("tags", () => {
  const tagged = (name: string, tags: string[]): SessionRecord => ({ ...s(name, null), tags });

  it("filters by #tag prefix and by plain words in tags", () => {
    const list = [tagged("a", ["prod", "web"]), tagged("b", ["staging"]), tagged("c", [])];
    expect(filterSessions(list, "#pro").map((x) => x.name)).toEqual(["a"]);
    expect(filterSessions(list, "staging").map((x) => x.name)).toEqual(["b"]);
    expect(filterSessions(list, "#prod a").map((x) => x.name)).toEqual(["a"]);
    expect(filterSessions(list, "#prod zzz")).toEqual([]);
    expect(filterSessions(list, "#").length).toBe(0);
  });

  it("parses, dedupes and collects tags", () => {
    expect(parseTags(" prod, #web ,, PROD,db ")).toEqual(["prod", "web", "db"]);
    const f = { ...emptyForm(), name: "n", host: "h", username: "u", tags: "x, y" };
    const r = parseForm(f, { requireName: true });
    expect(r.ok && r.value.tags).toEqual(["x", "y"]);
    expect(formFromSession({ ...s("t", null), tags: ["x", "y"] }).tags).toBe("x, y");
  });
});

describe("agent forwarding", () => {
  it("is kept for SSH and dropped for remote desktop sessions", () => {
    const f = { ...emptyForm(), name: "n", host: "h", username: "u", forwardAgent: true };
    const r = parseForm(f, { requireName: true });
    expect(r.ok && r.value.forwardAgent).toBe(true);
    const rdp = parseForm({ ...withProtocol(f, "rdp"), username: "" }, { requireName: true });
    expect(rdp.ok && rdp.value.forwardAgent).toBe(false);
  });
});

describe("startup command", () => {
  it("is trimmed, optional and one line", () => {
    const f = { ...emptyForm(), name: "n", host: "h", username: "u", startupCommand: "  cd /srv  " };
    const r = parseForm(f, { requireName: true });
    expect(r.ok && r.value.startupCommand).toBe("cd /srv");
    expect(parseForm({ ...f, startupCommand: "" }, { requireName: true })).toMatchObject({ ok: true, value: { startupCommand: null } });
    expect(parseForm({ ...f, startupCommand: "a\nb" }, { requireName: true })).toMatchObject({ ok: false, field: "startupCommand" });
  });

  it("keeps a session's own look and checks the size", () => {
    const f = { ...emptyForm(), name: "n", host: "h", username: "u", lookScheme: "solarized-dark", lookFontSize: "16", lookFont: " Menlo " };
    expect(parseForm(f, { requireName: true })).toMatchObject({
      ok: true,
      value: { appearance: { terminalScheme: "solarized-dark", fontSize: 16, fontFamily: "Menlo" } },
    });
    expect(parseForm({ ...f, lookFontSize: "99" }, { requireName: true })).toMatchObject({ ok: false, field: "lookFontSize" });
    // No terminal, no look.
    expect(parseForm({ ...f, filesOnly: true }, { requireName: true })).toMatchObject({ ok: true, value: { appearance: null } });
  });

  it("keeps Mosh sessions direct and without forwarding", () => {
    const f = { ...emptyForm(), name: "n", host: "h", username: "u", mosh: true, jumpVia: "ses-1", forwardAgent: true, x11Forward: true };
    expect(parseForm(f, { requireName: true })).toMatchObject({
      ok: true,
      value: { mosh: true, jumpVia: null, forwardAgent: false, x11Forward: false },
    });
    expect(parseForm({ ...f, filesOnly: true }, { requireName: true })).toMatchObject({ ok: true, value: { mosh: false, appearance: null, icon: null, s3: null } });
  });

  it("connects FTP sessions directly", () => {
    const f = { ...emptyForm(), name: "n", host: "h", username: "", protocol: "ftps" as const, port: "21", jumpVia: "ses-1" };
    expect(parseForm(f, { requireName: true })).toMatchObject({ ok: true, value: { protocol: "ftps", jumpVia: null } });
  });

  it("drops shell options from a files-only session", () => {
    const f = { ...emptyForm(), name: "n", host: "h", username: "u", filesOnly: true, startupCommand: "ls", forwardAgent: true, x11Forward: true };
    expect(parseForm(f, { requireName: true })).toMatchObject({
      ok: true,
      value: { filesOnly: true, startupCommand: null, forwardAgent: false, x11Forward: false },
    });
    expect(parseForm({ ...f, protocol: "telnet", port: "23" }, { requireName: true })).toMatchObject({ ok: true, value: { filesOnly: false, mosh: false, appearance: null, icon: null, s3: null } });
  });
});

describe("telnet sessions", () => {
  it("defaults to port 23, allows no user and keeps the jump host", () => {
    const f = { ...withProtocol(emptyForm(), "telnet"), name: "switch", host: "10.0.0.254", jumpVia: "ses-b" };
    expect(f.port).toBe("23");
    const r = parseForm(f, { requireName: true });
    expect(r.ok && r.value).toMatchObject({ protocol: "telnet", username: "", port: 23, jumpVia: "ses-b", auth: { kind: "password" } });
    expect(r.ok && r.value.forwardAgent).toBe(false);
    expect(authLabel({ auth: { kind: "password" }, hasSavedSecret: false, protocol: "telnet" })).toBe("Telnet");
    expect(targetLabel({ username: "", host: "10.0.0.254", port: 23, protocol: "telnet" })).toBe("10.0.0.254");
  });
});

describe("user@host:port in the host field", () => {
  it("splits targets", () => {
    expect(splitTarget("root@10.0.0.1:2222")).toEqual({ user: "root", host: "10.0.0.1", port: 2222 });
    expect(splitTarget("example.com")).toEqual({ user: undefined, host: "example.com" });
    expect(splitTarget("fe80::1")).toEqual({ user: undefined, host: "fe80::1" });
    expect(splitTarget("me@[fe80::1]:22")).toEqual({ user: "me", host: "fe80::1", port: 22 });
  });
  it("fills user and port unless they were set explicitly", () => {
    const f = { ...emptyForm(), host: "admin@sw1:2200" };
    const r = parseForm(f, { requireName: false });
    expect(r.ok && r.value).toMatchObject({ host: "sw1", username: "admin", port: 2200, name: "admin@sw1" });
    const explicit = parseForm({ ...f, username: "ops", port: "2022" }, { requireName: false });
    expect(explicit.ok && explicit.value).toMatchObject({ username: "ops", port: 2022 });
  });
});

describe("command palette filter", () => {
  it("matches every word in label, detail or group", async () => {
    const { filterPalette } = await import("./CommandPalette");
    const items = [
      { id: "1", label: "web-01", detail: "deploy@web1", group: "Sessions" as const, run: () => {} },
      { id: "2", label: "Settings", group: "Actions" as const, run: () => {} },
    ];
    expect(filterPalette(items, "web deploy").map((i) => i.id)).toEqual(["1"]);
    expect(filterPalette(items, "actions set").map((i) => i.id)).toEqual(["2"]);
    expect(filterPalette(items, "").length).toBe(2);
  });
});

describe("folder tree", () => {
  it("nests folders by / and counts sessions", () => {
    const list = [s("db1", "Production / DB"), s("web", "Production"), s("db2", "production/db"), s("loose", null), s("lab", "Lab")];
    const t = buildTree(list);
    expect(t.total).toBe(5);
    expect(t.folders.map((f) => f.name)).toEqual(["Lab", "Production"]);
    const prod = t.folders[1]!;
    expect(prod.total).toBe(3);
    expect(prod.sessions.map((x) => x.name)).toEqual(["web"]);
    expect(prod.folders[0]!.path).toBe("Production/DB");
    expect(prod.folders[0]!.sessions.map((x) => x.name)).toEqual(["db1", "db2"]);
    expect(t.sessions.map((x) => x.name)).toEqual(["loose"]);
    expect(allSessions(prod).map((x) => x.name).sort()).toEqual(["db1", "db2", "web"]);
    expect(folderPath(" a / /b ")).toEqual(["a", "b"]);
  });

  it("adds empty stored folders without counting them", () => {
    const t = buildTree([s("web", "Prod")], ["Prod/Empty", "Lab / Switches"]);
    expect(t.folders.map((f) => f.name)).toEqual(["Lab", "Prod"]);
    expect(t.folders[0]!.folders[0]!.path).toBe("Lab/Switches");
    expect(t.folders[0]!.total).toBe(0);
    expect(t.folders[1]!.folders.map((f) => f.name)).toEqual(["Empty"]);
    expect(t.folders[1]!.total).toBe(1);
  });

  it("works out folder paths and moves", () => {
    expect(parentFolder("A/B/C")).toBe("A/B");
    expect(parentFolder("A")).toBe("");
    expect(joinFolder("", " x ")).toBe("x");
    expect(joinFolder("A / B", "C")).toBe("A/B/C");
    expect(isInside("Prod/DB", "prod")).toBe(true);
    expect(isInside("Production", "Prod")).toBe(false);
    expect(folderDropPath("Prod/DB", "")).toBe("DB");
    expect(folderDropPath("Prod/DB", "Lab")).toBe("Lab/DB");
    expect(folderDropPath("Prod", "Prod/DB")).toBeNull();
    expect(folderDropPath("Prod", "prod")).toBeNull();
    expect(folderDropPath("Prod/DB", "Prod")).toBeNull();
    expect(folderDropPath("Lab", "")).toBeNull();
    expect(allFolderPaths([s("a", "Prod / DB"), s("b", null)], ["lab/x", "prod"])).toEqual(["lab", "lab/x", "prod", "prod/DB"]);
  });
});

describe("moveTargets", () => {
  const paths = ["Lab", "Prod", "Prod/DB", "Prod/DB/Replicas"];
  it("offers every other folder and the top level for a session", () => {
    expect(moveTargets(paths, { kind: "session", folder: "prod/db" })).toEqual(["", "Lab", "Prod", "Prod/DB/Replicas"]);
    expect(moveTargets(paths, { kind: "session", folder: null })).toEqual(paths);
  });
  it("never offers a folder itself, its children or its current parent", () => {
    expect(moveTargets(paths, { kind: "folder", path: "Prod/DB" })).toEqual(["", "Lab"]);
    expect(moveTargets(paths, { kind: "folder", path: "Lab" })).toEqual(["Prod", "Prod/DB", "Prod/DB/Replicas"]);
  });
});

describe("S3 sessions", () => {
  const base = () => ({ ...emptyForm(), protocol: "s3" as const, name: "logs", host: "s3.eu-central-1.amazonaws.com", port: "443", username: "AKIAEXAMPLE" });

  it("builds the S3 options and refuses bad buckets", () => {
    expect(parseForm({ ...base(), s3Bucket: "team-logs", s3Region: "eu-central-1" }, { requireName: true })).toMatchObject({
      ok: true,
      value: { protocol: "s3", jumpVia: null, auth: { kind: "password" }, s3: { bucket: "team-logs", region: "eu-central-1", pathStyle: false, https: true } },
    });
    expect(parseForm({ ...base(), s3Bucket: "Bad_Bucket" }, { requireName: true })).toMatchObject({ ok: false, field: "s3Bucket" });
    expect(parseForm({ ...base(), username: "", s3Bucket: "team-logs" }, { requireName: true })).toMatchObject({ ok: false, field: "username" });
  });

  it("keeps S3 options out of other session types", () => {
    const ssh = { ...emptyForm(), name: "web", host: "web1", username: "me", s3Bucket: "team-logs" };
    expect(parseForm(ssh, { requireName: true })).toMatchObject({ ok: true, value: { s3: null } });
  });
});

describe("old SSH algorithms option", () => {
  it("is kept for SSH sessions and dropped for others and Mosh", () => {
    const base = { ...emptyForm(), name: "sw", host: "10.0.0.250", username: "admin", legacySsh: true };
    const ssh = parseForm(base, { requireName: true });
    expect(ssh.ok && ssh.value.legacySsh).toBe(true);
    const telnet = parseForm(withProtocol({ ...base, port: "22" }, "telnet"), { requireName: true });
    expect(telnet.ok && telnet.value.legacySsh).toBe(false);
    const mosh = parseForm({ ...base, mosh: true }, { requireName: true });
    expect(mosh.ok && mosh.value.legacySsh).toBe(false);
    expect(formFromSession(withSessionDefaults({ name: "a", host: "h", port: 22, username: "u", auth: { kind: "password" }, folder: null, legacySsh: true })).legacySsh).toBe(true);
  });

  it("keeps implicit TLS only for FTPS sessions", () => {
    const o = { requireName: true };
    const base = { ...emptyForm(), name: "old", host: "ftp.example.com", implicitTls: true };
    const ftps = parseForm({ ...withProtocol(base, "ftps"), implicitTls: true, port: "990" }, o);
    expect(ftps.ok && ftps.value.implicitTls).toBe(true);
    const ftp = parseForm({ ...withProtocol(base, "ftp"), implicitTls: true }, o);
    expect(ftp.ok && ftp.value.implicitTls).toBe(false);
  });

  it("keeps automatic Telnet login only for Telnet sessions with a user name", () => {
    const o = { requireName: true };
    const base = withProtocol({ ...emptyForm(), name: "sw", host: "10.0.0.2", telnetLogin: true }, "telnet");
    const withUser = parseForm({ ...base, username: "admin" }, o);
    expect(withUser.ok && withUser.value.telnetLogin).toBe(true);
    const noUser = parseForm({ ...base, username: "" }, o);
    expect(noUser.ok && noUser.value.telnetLogin).toBe(false);
    const ssh = parseForm(withProtocol({ ...base, username: "admin" }, "ssh"), o);
    expect(ssh.ok && ssh.value.telnetLogin).toBe(false);
  });
});

describe("names of copies", () => {
  it("number copies instead of repeating a name", () => {
    expect(copyName("web", ["web"])).toBe("web (copy)");
    expect(copyName("web", ["web", "Web (Copy)"])).toBe("web (copy 2)");
    expect(copyName("web (copy 2)", ["web (copy)", "web (copy 2)"])).toBe("web (copy 3)");
  });
});

describe("sorted by hand", () => {
  it("says so for the folder itself, the top level included", () => {
    const list = [{ ...s("a", null), position: 0 }, s("b", "Lab"), { ...s("c", "Lab/Core"), position: 1 }];
    expect(sortedByHand(list, "")).toBe(true);
    expect(sortedByHand(list, "Lab")).toBe(false);
    expect(sortedByHand(list, "lab / core")).toBe(true);
    expect(sortedByHand([s("a", null)], "")).toBe(false);
  });
});
