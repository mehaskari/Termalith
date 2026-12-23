import { describe, expect, it, vi } from "vitest";
import { OPEN_WITHOUT_ASKING, asksBeforeOpening } from "./bulkOpen";
import { type Tab, closeOthersPlan, connected, duplicateKind, needsCloseConfirm, frontAfterReconnect, patched, replaceTab, sameLinks, sessionLinks, splitOpener } from "./tabs";

// A split pane's opener answers which terminal's connection it asked for.
vi.mock("../terminal/api", async (original) => ({
  ...(await original<typeof import("../terminal/api")>()),
  splitTerminal: (source: number) => async () => source,
}));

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

describe("a reconnected tab", () => {
  const pane = (key: number, source: number) => ({ key, open: async () => source });
  const fresh = (key: number, patch: Partial<Tab> = {}) => tab(key, { terminalId: undefined, ...patch });
  const sources = (t: Tab | undefined) => Promise.all((t?.splits ?? []).map((s) => s.open(80, 24, () => {}, () => {})));

  it("opens its panel and panes again, on the new connection", async () => {
    const old = tab(1, {
      ended: true,
      filesOpen: true,
      followFolder: true,
      shellFolder: { host: "web1", path: "/srv" },
      direction: "grid",
      splits: [pane(2, 1), pane(3, 1)],
    });
    const [waiting] = replaceTab([old, fresh(4, { startup: "uptime" })], 1, 4, 5);
    expect(waiting).toMatchObject({ key: 4, filesOpen: true, followFolder: true, direction: "grid", startup: "uptime" });
    expect(waiting?.terminalId).toBeUndefined();
    expect(waiting?.ended).toBeUndefined();
    expect(waiting?.shellFolder).toBeUndefined();

    const [now] = connected([waiting as Tab], 4, 40);
    expect(now).toMatchObject({ terminalId: 40, startup: undefined, filesOpen: true });
    expect(now?.splits.map((s) => [s.key, s.restored])).toEqual([
      [2, true],
      [3, true],
    ]);
    expect(await sources(now)).toEqual([40, 40]);
  });

  it("keeps both through an attempt that failed", async () => {
    let tabs = [tab(1, { ended: true, tunnelsOpen: true, splits: [pane(2, 1)] })];
    tabs = replaceTab([...tabs, fresh(3)], 1, 3, 4);
    tabs = patched(tabs, 3, { ended: true });
    tabs = connected(replaceTab([...tabs, fresh(4)], 3, 4, 5), 4, 40);
    expect(tabs[0]).toMatchObject({ key: 4, tunnelsOpen: true });
    expect(await sources(tabs[0])).toEqual([40]);
  });

  it("keeps a name the user gave it, and only that", () => {
    const again = (old: Tab) => replaceTab([old, fresh(4, { title: "web1" })], 1, 4, 5)[0]?.title;
    expect(again(tab(1, { title: "my server", renamed: true }))).toBe("my server");
    expect(again(tab(1, { title: "old name" }))).toBe("web1");
  });

  it("gets its own layout when several reconnect at once", async () => {
    let tabs = [
      tab(1, { filesOpen: true, splits: [pane(10, 1)] }),
      tab(2),
      tab(3, { snippetsOpen: true, direction: "column", splits: [pane(11, 3), pane(12, 3)] }),
    ];
    tabs = replaceTab([...tabs, fresh(20)], 1, 20, 21);
    tabs = replaceTab([...tabs, fresh(21)], 3, 21, 22);
    // The second one answers first.
    tabs = connected(connected(tabs, 21, 210), 20, 200);
    expect(keys(tabs)).toEqual([20, 2, 21]);
    expect(tabs[0]).toMatchObject({ filesOpen: true, direction: "row" });
    expect(tabs[0]?.snippetsOpen).toBeUndefined();
    expect(tabs[2]).toMatchObject({ snippetsOpen: true, direction: "column" });
    expect(await sources(tabs[0])).toEqual([200]);
    expect(await sources(tabs[2])).toEqual([210, 210]);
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
