import { describe, expect, it } from "vitest";
import { OPEN_WITHOUT_ASKING, asksBeforeOpening } from "./bulkOpen";
import { type Tab, closeOthersPlan, duplicateKind, needsCloseConfirm, frontAfterReconnect, patched, replaceTab, sameLinks, sessionLinks, splitOpener } from "./tabs";

const tab = (key: number, patch: Partial<Tab> = {}): Tab => ({
  key,
  title: `t${key}`,
  kind: "ssh",
  open: async () => key,
  splits: [],
  direction: "row",
  terminalId: key,
  ...patch,
});
const keys = (tabs: Tab[]) => tabs.map((t) => t.key);

describe("close others", () => {
  const tabs = [
    tab(1),
    tab(2),
    tab(3, { ended: true }),
    tab(4, { kind: "local" }),
    tab(5, { kind: "editor", dirty: true }),
    tab(6, { kind: "rdp" }),
  ];

  it("counts the connections it would end, so the setting can ask", () => {
    const plan = closeOthersPlan(tabs, 1, true);
    expect(keys(plan.close)).toEqual([2, 3, 4, 6]);
    expect(keys(plan.unsaved)).toEqual([5]);
    expect(plan.connected).toBe(2);
  });

  it("asks nothing when the setting is off or nothing is connected", () => {
    expect(closeOthersPlan(tabs, 1, false).connected).toBe(0);
    expect(closeOthersPlan([tab(1), tab(4, { kind: "local" })], 1, true).connected).toBe(0);
  });
});

describe("Mosh tabs", () => {
  const mosh = tab(1, { kind: "local", sessionId: "ses-1", reconnect: () => {} });

  it("count as connections, unlike local shells", () => {
    expect(needsCloseConfirm(mosh, true)).toBe(true);
    expect(needsCloseConfirm(tab(2, { kind: "local" }), true)).toBe(false);
  });

  it("duplicate as the session, not as a local shell", () => {
    expect(duplicateKind(mosh)).toBe("session");
    expect(duplicateKind(tab(2, { kind: "local" }))).toBe("shell");
    expect(duplicateKind(tab(3, { reconnect: () => {} }))).toBe("session");
    expect(duplicateKind(tab(4, { kind: "serial", reconnect: () => {} }))).toBeNull();
    expect(duplicateKind(tab(5, { kind: "tools" }))).toBeNull();
  });
});

describe("split panes", () => {
  it("of a Mosh tab open the session again, others share the terminal's connection", () => {
    const mosh = tab(1, { kind: "local", sessionId: "ses-1" });
    expect(splitOpener(mosh, 1)).toBe(mosh.open);
    const shell = tab(2, { kind: "local" });
    expect(splitOpener(shell, 2)).not.toBe(shell.open);
    const ssh = tab(3, { sessionId: "ses-1" });
    expect(splitOpener(ssh, 3)).not.toBe(ssh.open);
  });
});

describe("tab updates", () => {
  it("keep the array when nothing changes", () => {
    const tabs = [tab(1, { activity: true }), tab(2)];
    expect(patched(tabs, 1, { activity: true })).toBe(tabs);
    expect(patched(tabs, 9, { activity: true })).toBe(tabs);
    const next = patched(tabs, 2, { ended: true });
    expect(next[1]?.ended).toBe(true);
    expect(next[0]).toBe(tabs[0]);
  });

  it("put a reconnected tab where the old one was", () => {
    expect(keys(replaceTab([tab(1), tab(2), tab(3), tab(4)], 2, 4, 5))).toEqual([1, 4, 3]);
  });

  it("keep every place and the front tab when several reconnect at once", () => {
    // Tabs 1 and 3 dropped together; 1 was in use. They come back as 4 and 5.
    let tabs = [tab(1), tab(2), tab(3)];
    let front: number | null = 1;
    for (const [old, now] of [
      [1, 4],
      [3, 5],
    ] as const) {
      tabs = replaceTab([...tabs, tab(now)], old, now, now + 1);
      front = frontAfterReconnect(front, old, now, false);
    }
    expect(keys(tabs)).toEqual([4, 2, 5]);
    expect(front).toBe(4);
    // Reconnected by hand, the tab comes to the front.
    expect(frontAfterReconnect(2, 3, 5, true)).toBe(5);
  });
});

describe("link lights of the session list", () => {
  it("count as the same while no light changes", () => {
    const tabs = [tab(1, { sessionId: "a" }), tab(2, { sessionId: "b", ended: true })];
    const links = sessionLinks(tabs);
    expect(sameLinks(links, sessionLinks(patched(tabs, 1, { title: "new", activity: true })))).toBe(true);
    expect(sameLinks(links, sessionLinks(patched(tabs, 1, { ended: true })))).toBe(false);
    expect(sameLinks(links, sessionLinks(tabs.slice(1)))).toBe(false);
  });
});

describe("opening many sessions", () => {
  it("asks above the limit only", () => {
    expect(asksBeforeOpening(1)).toBe(false);
    expect(asksBeforeOpening(OPEN_WITHOUT_ASKING)).toBe(false);
    expect(asksBeforeOpening(OPEN_WITHOUT_ASKING + 1)).toBe(true);
  });
});
