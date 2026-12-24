import { useCallback, useRef, useState } from "react";
import {
  type DesktopInfo,
  type LogInfo,
  type Opener,
  type TerminalId,
  splitTerminal,
} from "../terminal/api";
import type { DiffTarget } from "../ui/DiffPane";
import type { LinkState } from "../ui/icons";

/**
 * Whether a tab can move into its own window (P8-10): a running terminal
 * without split panes. `null` when it can, else why not.
 */
export function moveBlocker(t: Pick<Tab, "kind" | "terminalId" | "ended" | "splits" | "reconnectAt">): string | null {
  if (!["local", "ssh", "serial", "telnet"].includes(t.kind)) return "Only terminal tabs can move to a window.";
  if (t.terminalId === undefined || t.ended || t.reconnectAt !== undefined) return "The terminal is not running.";
  if (t.splits.length > 0) return "Close the split panes first.";
  return null;
}

/**
 * A tab's link light (P-redesign): up when connected, wait while
 * connecting or reconnecting, down when the connection ended. `null` for
 * tabs that are not connections (tools, editor, compare, home).
 */
export function linkState(
  t: Pick<Tab, "kind" | "terminalId" | "ended" | "reconnectAt" | "desktop" | "desktopError">,
): LinkState | null {
  if (t.kind === "tools" || t.kind === "editor" || t.kind === "diff" || t.kind === "home") return null;
  if (t.kind === "desktop") {
    if (t.desktopError || t.desktop?.kind === "exited") return "down";
    return t.desktop ? "up" : "wait";
  }
  if (t.kind === "rdp") return t.ended ? "down" : "up";
  if (t.reconnectAt !== undefined) return "wait";
  if (t.ended || t.desktopError) return "down";
  return t.terminalId === undefined ? "wait" : "up";
}

/** A Mosh session: its client runs in a local terminal, but it is a connection to a saved session. */
export function isMosh(t: Pick<Tab, "kind" | "sessionId">): boolean {
  return t.kind === "local" && t.sessionId !== undefined;
}

/** Whether closing `t` should ask first: the setting is on and a remote connection is open. */
export function needsCloseConfirm(
  t: Pick<Tab, "kind" | "terminalId" | "ended" | "reconnectAt" | "desktop" | "desktopError" | "sessionId">,
  confirmClose: boolean,
): boolean {
  return confirmClose && (t.kind !== "local" || isMosh(t)) && linkState(t) === "up";
}

/**
 * What "Close others" does: the tabs it closes, those it keeps because of
 * unsaved changes, and how many connections it would end (asked about
 * first, when the setting says so).
 */
export function closeOthersPlan(
  tabs: Tab[],
  keep: number,
  confirmClose: boolean,
): { close: Tab[]; unsaved: Tab[]; connected: number } {
  const others = tabs.filter((t) => t.key !== keep);
  const close = others.filter((t) => !t.dirty);
  return {
    close,
    unsaved: others.filter((t) => t.dirty),
    connected: close.filter((t) => needsCloseConfirm(t, confirmClose)).length,
  };
}

/**
 * What "Duplicate" opens for a tab: another local shell, a new connection to
 * the same session (SSH and Mosh), or nothing.
 */
export function duplicateKind(t: Pick<Tab, "kind" | "sessionId" | "reconnect">): "shell" | "session" | null {
  if (t.kind === "local" && !isMosh(t)) return "shell";
  return (isMosh(t) || t.kind === "ssh") && t.reconnect ? "session" : null;
}

/**
 * What a new split pane runs: a shell on the same SSH connection or a local
 * shell; for Mosh the session again, as Mosh cannot share a connection.
 */
export function splitOpener(t: Pick<Tab, "kind" | "sessionId" | "open">, source: TerminalId): Opener {
  return isMosh(t) ? t.open : splitTerminal(source);
}

/** `tabs` with `patch` applied to tab `key`; the same array when nothing changes, so nothing renders. */
export function patched(tabs: Tab[], key: number, patch: Partial<Tab>): Tab[] {
  const t = tabs.find((x) => x.key === key);
  if (!t || (Object.keys(patch) as (keyof Tab)[]).every((k) => Object.is(t[k], patch[k]))) return tabs;
  return tabs.map((x) => (x === t ? { ...x, ...patch } : x));
}

/** What a reconnected tab takes over: its side panel, its split panes and the name the user gave it. */
function layout(t: Tab): Partial<Tab> & Pick<Tab, "splits"> {
  const { filesOpen, tunnelsOpen, snippetsOpen, followFolder, direction, splits } = t;
  const name = t.renamed ? { title: t.title, renamed: true } : {};
  return { filesOpen, tunnelsOpen, snippetsOpen, followFolder, direction, splits, ...name };
}

/**
 * Puts the tabs numbered `first` up to (not including) `end` in the place of
 * tab `old`, which goes: a reconnected tab keeps its place and its layout. By
 * number, as several tabs can reconnect at once, before any of them is drawn.
 */
export function replaceTab(tabs: Tab[], old: number, first: number, end: number): Tab[] {
  const isNew = (t: Tab) => t.key >= first && t.key < end;
  const added = tabs.filter(isNew);
  return tabs
    .filter((t) => !isNew(t))
    .flatMap((t) => (t.key === old ? added.map((n) => ({ ...n, ...layout(t) })) : [t]));
}

/**
 * Tab `key` is connected as terminal `id`. Panes taken over from before a
 * reconnect get new shells on this connection; they are drawn only from now
 * on, so none of them asks for one on the connection that is gone.
 */
export function connected(tabs: Tab[], key: number, id: TerminalId): Tab[] {
  return tabs.map((t) =>
    t.key === key
      ? {
          ...t,
          terminalId: id,
          startup: undefined,
          splits: t.splits.map((s) => ({ ...s, open: splitOpener(t, id), restored: true })),
        }
      : t,
  );
}

/** The tab in front after `old` reconnected as `now`; unless `show`, the one in use stays. */
export function frontAfterReconnect(inUse: number | null, old: number, now: number, show: boolean): number | null {
  return show || inUse === old || inUse === null ? now : inUse;
}

/** The best link state of each saved session that has open tabs. */
export function sessionLinks(tabs: Tab[]): Map<string, LinkState> {
  const rank: Record<LinkState, number> = { up: 3, wait: 2, down: 1 };
  const out = new Map<string, LinkState>();
  for (const t of tabs) {
    const state = t.sessionId ? linkState(t) : null;
    if (!state || !t.sessionId) continue;
    const prev = out.get(t.sessionId);
    if (!prev || rank[state] > rank[prev]) out.set(t.sessionId, state);
  }
  return out;
}

/** Whether two maps of link lights show the same. */
export function sameLinks(a: Map<string, LinkState>, b: Map<string, LinkState>): boolean {
  return a.size === b.size && [...a].every(([id, state]) => b.get(id) === state);
}

/** Panes in a tab split as a grid, the first terminal included. */
const GRID_PANES = 4;

export interface SplitPane {
  key: number;
  open: Opener;
  /** Opened again after a reconnect, not by the user just now. */
  restored?: boolean;
}

export interface Tab {
  key: number;
  title: string;
  /** The user chose the title, so a reconnect keeps it. */
  renamed?: boolean;
  kind: "local" | "ssh" | "serial" | "tools" | "desktop" | "editor" | "telnet" | "files" | "diff" | "rdp" | "home";
  /** A files tab on a protocol without terminals (FTP). */
  noShell?: boolean;
  /** The Files panel follows the folder of this tab's shell. */
  followFolder?: boolean;
  /** The folder and host the shell last reported (OSC 7). */
  shellFolder?: { host: string; path: string };
  open: Opener;
  terminalId?: TerminalId;
  /** Connection over (failed, or the remote shell exited). */
  ended?: boolean;
  /** The side panel (at most one); kept, but not shown, while the connection is down. */
  filesOpen?: boolean;
  /** Latest shortcut command for the main terminal of this tab. */
  command?: { seq: number; action: "find" | "copy" | "paste" | "save" | "move" };
  tunnelsOpen?: boolean;
  snippetsOpen?: boolean;
  /** Set when the connection was refused because the host key changed. */
  changedKey?: { host: string; port: number; presented: string; known: string[] };
  reconnect?: () => void;
  /** Extra panes beside the main terminal; shown once it is connected. */
  splits: SplitPane[];
  direction: "row" | "column" | "grid";
  /** Remote desktop tabs: the external client session (null while opening). */
  desktop?: DesktopInfo | null;
  desktopError?: string | null;
  sessionId?: string;
  /** Active session log of the main terminal. */
  log?: LogInfo | null;
  /** Editor tabs: the remote file and the SSH terminal whose connection is used. */
  edit?: { terminalId: TerminalId; dir: string; name: string };
  /** Editor has unsaved changes. */
  dirty?: boolean;
  /** Diff tabs: the two files compared. */
  diff?: { left: DiffTarget; right: DiffTarget };
  /** Connection lost: time (ms since epoch) of the automatic reconnect. */
  reconnectAt?: number;
  /** Local tabs: the shell id they were opened with (null = default). */
  shellId?: string | null;
  /** Command typed into the shell once it is ready (saved session option). */
  startup?: string;
  /** New output arrived while the tab was not shown. */
  activity?: boolean;
}

/**
 * The open tabs and which one is shown. `tabsRef` always holds the latest
 * list for callbacks that must not re-subscribe; `nextKey` numbers tabs and
 * split panes. `onReplace` hears that a tab gives way to the one numbered
 * `now` to reconnect, while the old one still exists.
 */
export function useTabs(onReplace: (old: Tab, now: number) => void) {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState<number | null>(null);
  const tabsRef = useRef<Tab[]>([]);
  tabsRef.current = tabs;
  const activeRef = useRef<number | null>(null);
  activeRef.current = active;
  const nextKey = useRef(1);

  const addTab = useCallback((title: string, kind: Tab["kind"], open: Opener) => {
    const key = nextKey.current++;
    setTabs((t) => [...t, { key, title, kind, open, splits: [], direction: "row" }]);
    setActive(key);
    return key;
  }, []);

  const renameTab = useCallback((key: number, title: string) => {
    setTabs((t) => patched(t, key, { title, renamed: true }));
  }, []);

  const patchTab = useCallback((key: number, patch: Partial<Tab>) => {
    setTabs((t) => patched(t, key, patch));
  }, []);

  const tabConnected = useCallback((key: number, id: TerminalId) => {
    setTabs((t) => connected(t, key, id));
  }, []);

  const splitTab = useCallback((tab: Tab, direction: Tab["direction"]) => {
    if (tab.terminalId === undefined) return;
    const source = tab.terminalId;
    // A grid fills up to four panes; a row or column adds one.
    const added = direction === "grid" ? Math.max(0, GRID_PANES - 1 - tab.splits.length) : 1;
    const panes = Array.from({ length: added }, () => ({ key: nextKey.current++, open: splitOpener(tab, source) }));
    setTabs((t) =>
      t.map((x) => (x.key === tab.key ? { ...x, direction, splits: [...x.splits, ...panes] } : x)),
    );
  }, []);

  const closeSplit = useCallback((tabKey: number, paneKey: number) => {
    setTabs((t) =>
      t.map((x) => (x.key === tabKey ? { ...x, splits: x.splits.filter((s) => s.key !== paneKey) } : x)),
    );
  }, []);

  const closeTab = useCallback((key: number) => {
    setTabs((t) => {
      const i = t.findIndex((x) => x.key === key);
      const rest = t.filter((x) => x.key !== key);
      setActive((a) => (a === key ? (rest[Math.max(0, i - 1)]?.key ?? null) : a));
      return rest;
    });
  }, []);

  /**
   * Closes a tab and opens its connection again in the same place. Unless
   * `show`, the tab in use stays in front: an automatic reconnect must not
   * send what is being typed to another server.
   */
  const reconnectTab = useCallback(
    (t: Tab, show: boolean) => {
      if (!t.reconnect) return;
      const first = nextKey.current;
      const inUse = activeRef.current;
      t.reconnect();
      const end = nextKey.current;
      if (end === first) {
        closeTab(t.key);
        return;
      }
      onReplace(t, end - 1);
      setTabs((ts) => replaceTab(ts, t.key, first, end));
      // Written now: the next tab to reconnect may come before a render.
      activeRef.current = frontAfterReconnect(inUse, t.key, end - 1, show);
      setActive(activeRef.current);
    },
    [closeTab, onReplace],
  );

  return { tabs, setTabs, tabsRef, active, setActive, nextKey, addTab, renameTab, patchTab, tabConnected, splitTab, closeSplit, closeTab, reconnectTab };
}
