import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { TerminalView } from "./terminal/TerminalView";
import {
  type AppInfo,
  DEFAULT_SETTINGS,
  type Settings,
  checkForUpdates,
  type UpdateInfo,
  getSettings,
  saveSettings,
  setFavorite,
  writeTerminal,
  type MacroStep,
  createMacro,
  type DroppedFile,
  type IpcError,
  type TerminalId,
  type SessionInput,
  type SessionRecord,
  appInfo,
  listFolders,
  type SharedSource,
  allowSharedSource,
  listSharedSources,
  syncShared,
  launchRequests,
  type LaunchRequest,
  listFolderIcons,
  setFolderIcon,
  type SessionIcon,
  createFolder,
  renameFolder,
  deleteFolder,
  moveSession,
  type CrashReport,
  crashReports,
  dismissCrashReports,
  createSession,
  deleteSession,
  forgetHostKey,
  forgetSessionSecret,
  isIpcError,
  listSessions,
  openLocalTerminal,
  openSerial,
  onLocalNetworkBlocked,
  serialSummary,
  splitTerminal,
  reorderSessions,
  updateSession,
  startLog,
  stopLog,
  type ShellChoice,
  listShells,
  localTerminal,
  masterLock,
  quitApp,
  setQuitGuard,
} from "./terminal/api";
import { DesktopPane } from "./ui/DesktopPane";
import { EditorPane } from "./ui/EditorPane";
import { DiffPane } from "./ui/DiffPane";
import { AuthPromptDialog } from "./ui/AuthPromptDialog";
import { KeysDialog } from "./ui/KeysDialog";
import { AboutDialog } from "./ui/AboutDialog";
import { CrashNotice } from "./ui/CrashNotice";
import { CommandPalette, type PaletteItem } from "./ui/CommandPalette";
import { Dialog } from "./ui/Dialog";
import { FilesPanel } from "./ui/FilesPanel";
import { FilesTab, filesTabConnection } from "./ui/FilesTab";
import { HostKeyDialog } from "./ui/HostKeyDialog";
import { LocalNetworkDialog } from "./ui/LocalNetworkDialog";
import { RdpViewer } from "./ui/RdpViewer";
import { TerminalPaneHeader, togglePanel } from "./ui/TerminalPaneHeader";
import { focusFirstItem, menuKeyDown } from "./ui/menuKeys";
import { ImportDialog } from "./ui/ImportDialog";
import { PasswordDialog } from "./ui/PasswordDialog";
import { SessionDialog } from "./ui/SessionDialog";
import { SharedSettingsDialog, needsAnswer } from "./ui/SharedSettingsDialog";
import { TunnelsPanel } from "./ui/TunnelsPanel";
import { useTunnelsAcrossReconnects } from "./app/tunnels";
import { FOLDER_REPORT_SETUP } from "./terminal/osc7";
import { MacroRecorder } from "./terminal/macro";
import { MacroSaveDialog } from "./ui/MacroSaveDialog";
import { ServerMonitor } from "./ui/ServerMonitor";
import { SnippetsPanel } from "./ui/SnippetsPanel";
import { NetworkTools } from "./ui/NetworkTools";
import { BroadcastDialog } from "./ui/BroadcastDialog";
import { type BroadcastState, pickableTargets, resolveTargets } from "./ui/broadcast";
import { InputQueue } from "./terminal/flow";
import { SettingsDialog } from "./ui/SettingsDialog";
import { UnlockDialog } from "./ui/MasterPassword";
import { SerialDialog } from "./ui/SerialDialog";
import { TransferSessionsDialog } from "./ui/TransferSessionsDialog";
import {
  type Tab,
  closeOthersPlan,
  duplicateKind,
  linkState,
  moveBlocker,
  needsCloseConfirm,
  patched,
  sameLinks,
  sessionLinks,
  useTabs,
} from "./app/tabs";
import { asksBeforeOpening } from "./app/bulkOpen";
import { readRecent, rememberRecent } from "./app/recent";
import { AppRail } from "./ui/AppRail";
import { FileDiff, FilePen, House, Wrench } from "lucide-react";
import { type HomeHandlers, HomeView } from "./ui/HomeView";
import { LinkLight, type LinkState } from "./ui/icons";
import { useMasterPassword } from "./app/useMasterPassword";
import { useIdleLock } from "./app/useIdleLock";
import { useHandlers } from "./app/useHandlers";
import { useTheme } from "./app/useTheme";
import { useConnectionPrompts } from "./app/useConnectionPrompts";
import { useShortcuts } from "./app/useShortcuts";
import { useTabLifecycle } from "./app/useTabLifecycle";
import { useConnections } from "./app/useConnections";
import { usePasswordPrompts } from "./app/usePasswordPrompts";
import { useUserPrompts } from "./app/useUserPrompts";
import { useLegacyPrompts } from "./app/useLegacyPrompts";
import { LegacyAlgorithmsDialog } from "./ui/LegacyAlgorithmsDialog";
import { UserNameDialog } from "./ui/UserNameDialog";
import { BulkEditDialog, applyBulk } from "./ui/BulkEditDialog";
import { UpdateToast, dismissedVersion } from "./ui/UpdateToast";
import { SessionIconGlyph } from "./ui/sessionIcons";
import { Sidebar, type SidebarHandlers } from "./ui/Sidebar";
import { type TypedConnection, parseTypedConnection } from "./ui/commandLine";
import { allFolderPaths, applyTypedConnection, copyName, emptyForm, normalizeFolder, parseForm, targetLabel } from "./ui/sessionList";

const RECONNECT_DELAY_MS = 5000;

type SessionDialogState =
  | { mode: "create"; folder?: string; prefill?: SessionInput }
  | { mode: "edit"; session: SessionRecord }
  | { mode: "quick" };

/** The picture of a tab that is not a connection (no link light). */
function TabGlyph({ kind }: { kind: Tab["kind"] }) {
  const Glyph = kind === "home" ? House : kind === "tools" ? Wrench : kind === "editor" ? FilePen : kind === "diff" ? FileDiff : null;
  return Glyph ? <Glyph size={14} className="tab-glyph" aria-hidden="true" /> : <span className={`tab-kind ${kind}`} aria-hidden="true" />;
}

/** What closing the other tabs ends. */
function othersText(connected: number): string {
  if (connected === 0) return "The other tabs will close.";
  return connected === 1
    ? "One of them is still connected. Closing it ends the connection."
    : `${connected} of them are still connected. Closing them ends the connections.`;
}

export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const { unlockOpen, setUnlockOpen, masterProtected, refreshMaster } = useMasterPassword();
  // Portable mode saves passwords only under a master password (ADR-033).
  const canSave = (info?.secretsAvailable ?? false) && (!info?.portable || masterProtected);
  const [sessions, setSessions] = useState<SessionRecord[]>([]);
  const [recent, setRecent] = useState<string[]>(() => readRecent());
  const [notice, setNotice] = useState<string | null>(null);
  const tunnels = useTunnelsAcrossReconnects(setNotice);
  const { tabs, setTabs, tabsRef, active, setActive, addTab, renameTab, patchTab, tabConnected, splitTab, closeSplit, closeTab, reconnectTab } =
    useTabs(tunnels.keep);
  const [sessionDialog, setSessionDialog] = useState<SessionDialogState | null>(null);
  const { passwordRequest, askPassword, answerPassword } = usePasswordPrompts();
  const { legacyRequest, askLegacy, answerLegacy } = useLegacyPrompts();
  const { userRequest, askUser, answerUser } = useUserPrompts();
  const { hostKeyPrompt: currentPrompt, answerHostKey, authPrompt, answerAuth } = useConnectionPrompts();
  const [confirmDelete, setConfirmDelete] = useState<SessionRecord | null>(null);
  const [bulkEdit, setBulkEdit] = useState<SessionRecord[] | null>(null);
  const [bulkDelete, setBulkDelete] = useState<SessionRecord[] | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState<Tab | null>(null);
  const [confirmClose, setConfirmClose] = useState<Tab | null>(null);
  /** "Close others" would end connections: the tab to keep. */
  const [confirmOthers, setConfirmOthers] = useState<number | null>(null);
  /** Many sessions are about to open at once. */
  const [confirmOpen, setConfirmOpen] = useState<{ sessions: SessionRecord[]; broadcast: boolean } | null>(null);
  /** Quitting was held: how many connections are open. */
  const [confirmQuit, setConfirmQuit] = useState<number | null>(null);
  const [keysOpen, setKeysOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [crashes, setCrashes] = useState<CrashReport[]>([]);
  const [tabMenu, setTabMenu] = useState<{ key: number; x: number; y: number } | null>(null);
  const tabMenuRef = useRef<HTMLDivElement>(null);
  /** Focus returns here when the tab menu closes from the keyboard. */
  const tabMenuOpener = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (tabMenu) focusFirstItem(tabMenuRef.current);
  }, [tabMenu]);
  const closeTabMenu = () => {
    setTabMenu(null);
    tabMenuOpener.current?.focus();
  };
  // Keep the menu inside the window (the last tab sits at the right edge).
  useLayoutEffect(() => {
    const menu = tabMenuRef.current;
    if (!menu) return;
    const r = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(8, Math.min(r.left, window.innerWidth - r.width - 8))}px`;
    menu.style.top = `${Math.max(8, Math.min(r.top, window.innerHeight - r.height - 8))}px`;
  }, [tabMenu]);
  // The tab in use is always in view, however it was chosen.
  useEffect(() => {
    if (active !== null)
      document.getElementById(`tab-${active}`)?.parentElement?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active, tabs.length]);
  /** Arrow keys switch tabs (focus follows), Enter goes into the tab, Delete closes, F2 renames, Shift+F10 opens the menu. */
  const tabKey = (e: React.KeyboardEvent<HTMLButtonElement>, t: Tab) => {
    const i = tabs.findIndex((x) => x.key === t.key);
    const to = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to !== undefined) {
      e.preventDefault();
      const next = tabs[(to + tabs.length) % tabs.length];
      if (next) {
        setActive(next.key);
        document.getElementById(`tab-${next.key}`)?.focus();
      }
    } else if (e.key === "Enter" && !e.repeat) {
      // Into the tab's content (the terminal, the file list, …).
      e.preventDefault();
      document
        .getElementById(`pane-${t.key}`)
        ?.querySelector<HTMLElement>("textarea, input, select, button:not(:disabled)")
        ?.focus();
    } else if (e.key === "Delete") {
      e.preventDefault();
      requestClose(t.key);
      // Keep keyboard users in the tab bar (unless a confirmation opened).
      setTimeout(() => {
        if (document.activeElement === document.body)
          document.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.focus();
      }, 50);
    } else if (e.key === "F2") {
      e.preventDefault();
      setRenaming(t.key);
    } else if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      e.preventDefault();
      tabMenuOpener.current = e.currentTarget;
      const r = e.currentTarget.getBoundingClientRect();
      setTabMenu({ key: t.key, x: r.left, y: r.bottom });
    }
  };
  const [renaming, setRenaming] = useState<number | null>(null);
  /** macOS blocked a local connection; shown once until dismissed. */
  const [localNetworkHelp, setLocalNetworkHelp] = useState(false);
  const localNetworkDismissed = useRef(false);
  useEffect(
    () =>
      onLocalNetworkBlocked(() => {
        if (!localNetworkDismissed.current) setLocalNetworkHelp(true);
      }),
    [],
  );
  const [dropped, setDropped] = useState<DroppedFile[] | null>(null);
  /** A folder dropped while the Network tools tab is active (for the file servers). */
  const [toolsFolder, setToolsFolder] = useState<DroppedFile | null>(null);
  /** Files are being dragged over the window. */
  const [fileHover, setFileHover] = useState(false);
  const [confirmForget, setConfirmForget] = useState<Tab | null>(null);
  const [importing, setImporting] = useState(false);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const didCheckUpdates = useRef(false);
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [serialOpen, setSerialOpen] = useState(false);
  const [broadcast, setBroadcast] = useState<BroadcastState | null>(null);
  const [broadcastPicker, setBroadcastPicker] = useState<number | null>(null);
  /** Tabs just opened from a folder to broadcast to (ticked in the dialog, may still be connecting). */
  const [broadcastGroup, setBroadcastGroup] = useState<number[] | null>(null);
  const broadcastQueues = useRef(new Map<number, { terminalId: number; queue: InputQueue }>());
  const [transferMode, setTransferMode] = useState<"export" | "import" | null>(null);
  /** Export only this folder (from its menu). */
  const [exportFolder, setExportFolder] = useState<string | undefined>(undefined);
  const theme = useTheme(settings.theme);
  // Master password: lock saved passwords after idle time (Settings).
  useIdleLock(settings.autoLockMinutes, masterProtected, () => {
    void masterLock().then(() => {
      setUnlockOpen(true);
      setNotice(
        `Saved passwords were locked after ${settings.autoLockMinutes} min without use. Open connections stay open.`,
      );
    }, () => {});
  });
  const activeRef = useRef<Tab | undefined>(undefined);

  const [folders, setFolders] = useState<string[]>([]);
  const [folderIcons, setFolderIcons] = useState<Map<string, SessionIcon>>(new Map());
  const refresh = useCallback(() => {
    listSessions().then(setSessions, (e) => setNotice(`Could not load sessions: ${String(e?.message ?? e)}`));
    listFolders().then(setFolders, () => {});
    listFolderIcons().then((list) => setFolderIcons(new Map(list.map(([p, i]) => [p.toLowerCase(), i]))), () => {});
  }, []);
  const failed = useCallback((e: unknown) => setNotice(String((e as { message?: string })?.message ?? e)), []);

  /** Closes a tab, asking first if an editor has unsaved changes. */
  const requestClose = useCallback(
    (key: number) => {
      const t = tabsRef.current.find((x) => x.key === key);
      if (t?.dirty) setConfirmDiscard(t);
      else if (t && needsCloseConfirm(t, settings.confirmClose)) setConfirmClose(t);
      else closeTab(key);
    },
    [closeTab, settings.confirmClose],
  );

  // The backend holds a close or quit while this is true (ADR-044 follow-up).
  const connectedCount = tabs.filter((x) => needsCloseConfirm(x, true)).length;
  const askOnQuit = settings.confirmClose && connectedCount > 0;
  useEffect(() => {
    setQuitGuard(askOnQuit).catch(() => {});
  }, [askOnQuit]);

  const openEditor = useCallback(
    (terminalId: TerminalId, dir: string, name: string) => {
      const existing = tabsRef.current.find(
        (t) => t.edit && t.edit.terminalId === terminalId && t.edit.dir === dir && t.edit.name === name,
      );
      if (existing) {
        setActive(existing.key);
        return;
      }
      const key = addTab(name, "editor", openLocalTerminal);
      patchTab(key, { edit: { terminalId, dir, name } });
    },
    [addTab, patchTab],
  );

  // Read through a ref so shortcut handlers keep a stable openLocal.
  const localPrefs = useRef<{ shells: ShellChoice[]; defaultShell: string | null }>({ shells: [], defaultShell: null });
  const [shells, setShells] = useState<ShellChoice[]>([]);
  localPrefs.current = { shells, defaultShell: settings.defaultShell };

  /** Opens a local terminal with `shellId`, else the preferred shell. */
  const openDiff = useCallback(
    (terminalId: TerminalId, a: { dir: string; name: string }, b: { dir: string; name: string }) => {
      const key = addTab(`${a.name} ↔ ${b.name}`, "diff", openLocalTerminal);
      patchTab(key, { diff: { left: { terminalId, ...a }, right: { terminalId, ...b } } });
    },
    [addTab, patchTab],
  );

  const openLocal = useCallback(
    (shellId?: string) => {
      const { shells: list, defaultShell } = localPrefs.current;
      const id = shellId ?? (list.some((s) => s.id === defaultShell) ? defaultShell : null);
      // No choice: the system default, which the backend lists first.
      const name = (id ? list.find((s) => s.id === id) : list[0])?.name ?? "Local";
      const key = addTab(name, "local", localTerminal(id));
      patchTab(key, { shellId: id });
      return key;
    },
    [addTab, patchTab],
  );


  const { connect, connectAs, openFilesTab, runDesktop, connectSaved } = useConnections({
    addTab,
    patchTab,
    renameTab,
    askPassword,
    askLegacy,
    askUser,
    refresh,
    notify: setNotice,
    canSave,
    embeddedDesktops: settings.embeddedRdp,
  });

  /** Opens the sessions of a folder and offers to type into all of them at once. */
  const openAndBroadcast = useCallback(
    (list: SessionRecord[]) => {
      if (broadcast) {
        setNotice("Stop the current broadcast first.");
        return;
      }
      const keys = list.map((s) => connectSaved(s)).filter((k): k is number => k !== undefined);
      const [first, ...rest] = keys;
      if (first === undefined || rest.length === 0) return;
      setActive(first);
      setBroadcastGroup(rest);
      setBroadcastPicker(first);
    },
    [broadcast, connectSaved, setActive],
  );

  /** Opens several sessions (a folder, a selection, `--folder`), asking first when they are many. */
  const openAll = (list: SessionRecord[], broadcast = false, confirmed = false) => {
    if (!confirmed && asksBeforeOpening(list.length)) setConfirmOpen({ sessions: list, broadcast });
    else if (broadcast) openAndBroadcast(list);
    else list.forEach((s) => openSaved(s));
  };

  /** Opens what the command line asked for (kept current for the startup effect). */
  const launchRef = useRef<(requests: LaunchRequest[], saved: SessionRecord[]) => void>(() => {});
  launchRef.current = (requests, saved) => {
    const inFolder = (s: SessionRecord, path: string) => {
      const f = normalizeFolder(s.folder).toLowerCase();
      const p = normalizeFolder(path).toLowerCase();
      return p !== "" && (f === p || f.startsWith(`${p}/`));
    };
    let opened = 0;
    for (const r of requests) {
      if (r.kind === "session") {
        const s = saved.find((x) => x.name.toLowerCase() === r.name.toLowerCase());
        if (s) {
          connectSaved(s);
          opened++;
        } else setNotice(`No saved session is called "${r.name}".`);
      } else if (r.kind === "local") {
        openLocal();
        opened++;
      } else if (r.kind === "folder") {
        const list = saved.filter((s) => inFolder(s, r.path));
        if (list.length === 0) setNotice(`No sessions in folder "${r.path}".`);
        openAll(list);
        opened += list.length;
      } else {
        const t = parseTypedConnection(r.text);
        if (t) {
          connectTyped(t);
          opened++;
        } else setNotice(`Could not read "${r.text}" as a connection.`);
      }
    }
    // Nothing could be opened: the home screen shows.
  };
  /** Shared files whose sensitive settings wait for a yes or no. */
  const [sharedQuestions, setSharedQuestions] = useState<SharedSource[]>([]);
  const sharedQuestion = sharedQuestions[0];
  const answerShared = (source: SharedSource, allow: boolean | null) => {
    setSharedQuestions((q) => q.filter((s) => s.id !== source.id));
    if (allow === null) return;
    allowSharedSource(source.id, allow)
      .then(() => (allow ? syncShared() : undefined))
      .then(refresh, (e) => setNotice(isIpcError(e) ? e.message : String(e)));
  };
  const didOpenInitialTab = useRef(false);
  useEffect(() => {
    appInfo().then(setInfo, () => setInfo({ version: "?", secretsAvailable: false, agentAvailable: false }));
    crashReports().then(setCrashes, () => {});
    refresh();
    // Shared session files are read again at every start.
    listSharedSources().then(
      (list) => {
        if (list.length === 0) return;
        void syncShared()
          .then(() => {
            refresh();
            return listSharedSources();
          })
          .then((now) => setSharedQuestions(now.filter(needsAnswer)), () => {});
      },
      () => {},
    );
    // The first tab uses the preferred shell, so wait for settings and the
    // shell list. StrictMode runs effects twice in development; open once.
    void Promise.all([
      getSettings().then(
        (s) => {
          setSettings(s);
          localPrefs.current.defaultShell = s.defaultShell;
          // One quiet request at startup (Settings can turn it off); only a
          // newer version is shown, and a version put off with "Later" is not.
          if (s.updateCheck && !didCheckUpdates.current) {
            didCheckUpdates.current = true;
            checkForUpdates().then(
              (u) => u.newer && u.latest !== dismissedVersion() && setUpdate(u),
              () => {},
            );
          }
        },
        () => {},
      ),
      listShells().then(
        (list) => {
          setShells(list);
          localPrefs.current.shells = list;
        },
        () => {},
      ),
    ]).then(async () => {
      if (didOpenInitialTab.current) return;
      didOpenInitialTab.current = true;
      // Command-line switches (--session, --folder, ssh://…) replace the
      // first local terminal.
      const requests = await launchRequests().catch(() => []);
      // Without command-line requests the home screen shows (no tabs).
      if (requests.length === 0) return;
      const saved = await listSessions().catch(() => [] as SessionRecord[]);
      launchRef.current(requests, saved);
    });
    const unlistenDrop = listen<DroppedFile[]>("files-dropped", (e) => {
      const tab = activeRef.current;
      if (tab?.kind === "tools") {
        const folder = e.payload.find((f) => f.folder);
        if (folder) setToolsFolder(folder);
        else setNotice("Drop a folder to share it with the file servers.");
        return;
      }
      if (!(tab?.filesOpen || tab?.kind === "files") || tab.terminalId === undefined || tab.ended)
        setNotice("To upload, open Files on a connected SSH tab and drop the files again.");
      else if (e.payload.length === 0)
        setNotice("Nothing to upload: only files and folders can be dropped (a folder may be too large to read).");
      else setDropped(e.payload);
    });
    const unlistenHover = listen<boolean>("files-hover", (e) => setFileHover(e.payload));
    const unlistenQuit = listen("quit-requested", () =>
      setConfirmQuit(tabsRef.current.filter((x) => needsCloseConfirm(x, true)).length),
    );
    return () => {
      void unlistenDrop.then((f) => f());
      void unlistenHover.then((f) => f());
      void unlistenQuit.then((f) => f());
    };
  }, [refresh, openLocal]);

  /** The sudo password for browsing files as root; used once, never saved. */
  const askSudoPassword = (target: string) =>
    askPassword({ target: `sudo on ${target}`, kind: "password", canSave: false, retry: null }).then(
      (a) => a?.password ?? null,
    );
  /** A connection typed in the palette: SSH opens at once, others prefill New session. */
  function connectTyped(t: TypedConnection) {
    const form = applyTypedConnection({ ...emptyForm(), name: t.host }, t);
    const parsed = parseForm(form, { requireName: false });
    if (!parsed.ok) {
      setNotice(parsed.message);
      return;
    }
    if (t.protocol === "ssh" && !t.mosh && !t.filesOnly) {
      connect({ quick: parsed.value }, targetLabel(parsed.value), {
        canSave: false,
        keyAuth: parsed.value.auth.kind === "keyFile",
        savedSecret: false,
      });
    } else {
      setSessionDialog({ mode: "create", prefill: parsed.value });
    }
  }

  async function submitSession(value: SessionInput) {
    const d = sessionDialog;
    if (!d) return;
    if (d.mode === "quick") {
      setSessionDialog(null);
      connect({ quick: value }, targetLabel(value), {
        canSave: false,
        keyAuth: value.auth.kind === "keyFile",
        savedSecret: false,
      });
      return;
    }
    if (d.mode === "edit") await updateSession(d.session.id, value);
    else await createSession(value);
    setSessionDialog(null);
    refresh();
  }

  useShortcuts({
    tabs,
    active,
    settings,
    setActive,
    setSettings,
    openLocal,
    requestClose,
    openPalette: () => setPaletteOpen(true),
    patchTab,
  });
  const now = useTabLifecycle({ tabs, setTabs, tabsRef, active, patchTab, reconnectTab });

  useEffect(() => {
    if (!tabMenu) return;
    const close = (e: MouseEvent) => {
      if (!(e.target as Element).closest?.(".tab-menu")) setTabMenu(null);
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setTabMenu(null);
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [tabMenu]);

  /** A new tab like `t`: another local shell, or a new connection to the same session. */
  function duplicateTab(t: Tab) {
    const kind = duplicateKind(t);
    if (kind === "shell") openLocal(t.shellId ?? undefined);
    else if (kind === "session") t.reconnect?.();
  }

  /** Opens the tab's terminal in its own window; the tab goes away once it moved. */
  function moveToWindow(t: Tab) {
    // Broadcast and macro recording belong to this window's tabs.
    if (broadcast && (broadcast.source === t.key || broadcast.targets.includes(t.key))) setBroadcast(null);
    if (recording?.key === t.key) setRecording(null);
    patchTab(t.key, { command: { seq: performance.now(), action: "move" } });
  }

  /** Closes every other tab, asking first when that ends connections; unsaved editors stay. */
  function closeOthers(keep: number, confirmed = false) {
    const plan = closeOthersPlan(tabsRef.current, keep, settings.confirmClose);
    if (plan.connected > 0 && !confirmed) {
      setConfirmOthers(keep);
      return;
    }
    for (const t of plan.close) closeTab(t.key);
    setActive(keep);
    if (plan.unsaved.length) setNotice(`Kept ${plan.unsaved.map((t) => t.title).join(", ")}: unsaved changes.`);
  }

  const tiled = broadcast?.tiled ?? false;
  const inBroadcast = (key: number) =>
    broadcast !== null && (broadcast.source === key || broadcast.targets.includes(key));

  // Stop broadcasting when the source tab closes or its session ends.
  useEffect(() => {
    if (!broadcast) return;
    const src = tabs.find((t) => t.key === broadcast.source);
    if (!src || src.ended) setBroadcast(null);
  }, [tabs, broadcast]);

  const [recording, setRecording] = useState<{ key: number; recorder: MacroRecorder } | null>(null);
  const [macroToSave, setMacroToSave] = useState<MacroStep[] | null>(null);
  const [macrosVersion, setMacrosVersion] = useState(0);

  // A closed tab ends its recording; nothing typed there is kept.
  useEffect(() => {
    if (recording && !tabs.some((t) => t.key === recording.key)) setRecording(null);
  }, [recording, tabs]);

  const sessionById = useMemo(() => new Map(sessions.map((x) => [x.id, x])), [sessions]);
  /** Looks already merged into these settings, by content: the terminal keeps the same object. */
  const looks = useMemo(() => new Map<string, Settings>(), [settings]);
  /** A session's own font and colors over the settings. */
  const settingsFor = (sessionId: string | undefined): Settings => {
    const look = sessionId ? sessionById.get(sessionId)?.appearance : null;
    if (!look) return settings;
    const key = JSON.stringify(look);
    let merged = looks.get(key);
    if (!merged) {
      merged = {
        ...settings,
        fontFamily: look.fontFamily ?? settings.fontFamily,
        fontSize: look.fontSize ?? settings.fontSize,
        terminalScheme: look.terminalScheme ?? settings.terminalScheme,
      };
      looks.set(key, merged);
    }
    return merged;
  };

  const mirrorInput = (sourceKey: number, data: string) => {
    if (recording?.key === sourceKey) recording.recorder.add(data);
    if (!broadcast || broadcast.source !== sourceKey) return;
    for (const { key, terminalId } of resolveTargets(broadcast, tabs).live) {
      let q = broadcastQueues.current.get(key);
      if (q?.terminalId !== terminalId) {
        q = { terminalId, queue: new InputQueue((typed) => writeTerminal(terminalId, typed), () => {}) };
        broadcastQueues.current.set(key, q);
      }
      void q.queue.push(data);
    }
  };

  async function toggleLog(tab: Tab) {
    if (tab.terminalId === undefined) return;
    try {
      if (tab.log) {
        await stopLog(tab.terminalId);
        patchTab(tab.key, { log: null });
        setNotice(`Session log saved: ${tab.log.path}`);
      } else {
        const log = await startLog(tab.terminalId, tab.title);
        patchTab(tab.key, { log });
      }
    } catch (e) {
      setNotice(`Session log: ${isIpcError(e) ? e.message : String(e)}`);
    }
  }

  const activeTab = tabs.find((t) => t.key === active);
  activeRef.current = activeTab;

  function onTabFailed(tab: Tab, e: unknown) {
    if (!isIpcError(e) || e.code !== "host_key_changed") return;
    const d = (e as IpcError).detail as Tab["changedKey"] | undefined;
    if (d && typeof d.host === "string") patchTab(tab.key, { changedKey: d });
  }

  async function forget(tab: Tab) {
    setConfirmForget(null);
    if (!tab.changedKey) return;
    try {
      const r = await forgetHostKey(tab.changedKey.host, tab.changedKey.port);
      patchTab(tab.key, { changedKey: undefined });
      setNotice(
        r.remainingInUserFile > 0
          ? `Removed ${r.removed} key(s) from Termalith. The old key is also in your OpenSSH known_hosts; remove it there with: ssh-keygen -R ${tab.changedKey.host}`
          : `Removed ${r.removed} recorded key(s). Reconnect to review the new key.`,
      );
    } catch (err) {
      setNotice(`Could not remove the key: ${String((err as IpcError)?.message ?? err)}`);
    }
  }

  const openTools = () => {
    const existing = tabs.find((t) => t.kind === "tools");
    if (existing) setActive(existing.key);
    else addTab("Network tools", "tools", openLocalTerminal);
  };
  /** The home screen: shown without tabs, else as its own tab. */
  const openHome = () => {
    if (tabs.length === 0) return;
    const existing = tabs.find((t) => t.kind === "home");
    if (existing) setActive(existing.key);
    else addTab("Home", "home", openLocalTerminal);
  };
  /** Opens a saved session and remembers it for the home screen. */
  const openSaved = (s: SessionRecord) => {
    rememberRecent(s.id);
    setRecent(readRecent());
    return connectSaved(s);
  };
  /** Typed on the home screen; returns why it could not be read. */
  const connectTypedText = (text: string): string | null => {
    const t = parseTypedConnection(text);
    if (!t) return `"${text}" is not a saved session or a connection. Try user@host, ssh://host:2222 or telnet 10.0.0.1.`;
    connectTyped(t);
    return null;
  };
  // The same map while no light changes, so the lists do not render again.
  const linksRef = useRef(new Map<string, LinkState>());
  const newLinks = sessionLinks(tabs);
  if (!sameLinks(linksRef.current, newLinks)) linksRef.current = newLinks;
  const links = linksRef.current;
  /** The session list's handlers: fixed functions, so it renders only when its data changes. */
  const sidebarHandlers = useHandlers<SidebarHandlers>({
    onSetFolderIcon: (path, icon) => void setFolderIcon(path, icon).then(refresh, failed),
    onConnect: openSaved,
    onOpenAll: (list) => openAll(list),
    onOpenAndBroadcast: (list) => openAll(list, true),
    onOpenFiles: openFilesTab,
    onConnectAs: (s) => {
      rememberRecent(s.id);
      setRecent(readRecent());
      void connectAs(s);
    },
    onEdit: (s) => setSessionDialog({ mode: "edit", session: s }),
    onDelete: setConfirmDelete,
    onForgetSecret: (s) => forgetSessionSecret(s.id).then(refresh, (e) => setNotice(String(e?.message ?? e))),
    onNew: (folder) => setSessionDialog({ mode: "create", folder }),
    onCreateFolder: (path) => createFolder(path).then(refresh),
    onRenameFolder: (from, to) =>
      renameFolder(from, to).then(refresh, (e) => {
        failed(e);
        throw e;
      }),
    onDeleteFolder: (path) => deleteFolder(path).then(refresh, failed),
    onMoveSession: (s, folder) => moveSession(s.id, folder).then(refresh, failed),
    onImport: () => setImporting(true),
    onToggleFavorite: (s) => setFavorite(s.id, !s.favorite).then(refresh, (e) => setNotice(String(e?.message ?? e))),
    onReorder: (folder, ids) => void reorderSessions(folder, ids).then(refresh, failed),
    onExportFolder: (path) => {
      setExportFolder(path);
      setTransferMode("export");
    },
    onBulkEdit: (list) => list.length > 0 && setBulkEdit(list),
    onBulkDelete: (list) => list.length > 0 && setBulkDelete(list),
    onDuplicate: (s) => {
      const { id: _id, hasSavedSecret: _h, favorite: _f, updatedAt: _u, shared: _s, position: _p, ...input } = s;
      createSession({ ...input, name: copyName(s.name, sessions.map((x) => x.name)) }).then(refresh, (e) => setNotice(String(e?.message ?? e)));
    },
  });
  const homeHandlers = useHandlers<HomeHandlers>({
    onConnect: openSaved,
    onConnectTyped: connectTypedText,
    onNewSession: () => setSessionDialog({ mode: "create" }),
    onLocalTerminal: () => openLocal(),
    onSerial: () => setSerialOpen(true),
    onTools: openTools,
    onImport: () => setTransferMode("import"),
  });
  const home = <HomeView sessions={sessions} recent={recent} links={links} {...homeHandlers} />;

  return (
    <div className="app">
      <AppRail
        homeActive={tabs.length === 0 || activeTab?.kind === "home"}
        toolsActive={activeTab?.kind === "tools"}
        shells={shells}
        onHome={openHome}
        onQuickConnect={() => setSessionDialog({ mode: "quick" })}
        onLocalTerminal={(id) => openLocal(id)}
        onSerial={() => setSerialOpen(true)}
        onTools={openTools}
        onKeys={() => setKeysOpen(true)}
        onImport={() => setImporting(true)}
        onImportSessions={() => setTransferMode("import")}
        onExport={() => setTransferMode("export")}
        onSettings={() => setSettingsOpen(true)}
        onAbout={() => setAboutOpen(true)}
      />
      <Sidebar sessions={sessions} folders={folders} folderIcons={folderIcons} links={links} {...sidebarHandlers} />
      <main className="workspace">
        <div
          className="tabbar"
          role="tablist"
          aria-label="Open tabs"
          // A plain mouse wheel scrolls the tabs sideways.
          onWheel={(e) => {
            if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) e.currentTarget.scrollLeft += e.deltaY;
          }}
        >
          {tabs.map((t) => (
            <div
              key={t.key}
              className={`tab ${t.key === active ? "active" : ""} ${broadcast && (broadcast.source === t.key || broadcast.targets.includes(t.key)) ? "broadcasting" : ""}`}
              role="presentation"
              onContextMenu={(e) => {
                e.preventDefault();
                tabMenuOpener.current = document.getElementById(`tab-${t.key}`);
                setTabMenu({ key: t.key, x: e.clientX, y: e.clientY });
              }}
            >
              {renaming === t.key ? (
                <input
                  className="tab-rename"
                  autoFocus
                  defaultValue={t.title}
                  aria-label="Tab name"
                  onFocus={(e) => e.target.select()}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") e.currentTarget.blur();
                    if (e.key === "Escape") {
                      e.currentTarget.value = t.title;
                      e.currentTarget.blur();
                    }
                  }}
                  onBlur={(e) => {
                    const name = e.target.value.trim().slice(0, 80);
                    if (name) renameTab(t.key, name);
                    setRenaming(null);
                  }}
                />
              ) : (
                <button
                  type="button"
                  role="tab"
                  id={`tab-${t.key}`}
                  aria-selected={t.key === active}
                  aria-controls={`pane-${t.key}`}
                  tabIndex={t.key === active ? 0 : -1}
                  className="tab-title"
                  onClick={() => setActive(t.key)}
                  onDoubleClick={() => setRenaming(t.key)}
                  onKeyDown={(e) => tabKey(e, t)}
                >
                  {(() => {
                    const state = linkState(t);
                    const session = t.sessionId ? sessionById.get(t.sessionId) : undefined;
                    return (
                      <>
                        {state ? <LinkLight state={state} /> : <TabGlyph kind={t.kind} />}
                        {session?.icon && <SessionIconGlyph icon={session.icon} size={13} className="tab-icon" />}
                      </>
                    );
                  })()}
                  {t.title}
                  {t.activity && t.key !== active && (
                    <span className="tab-activity" title="New output" aria-label="new output" />
                  )}
                </button>
              )}
              {/* Not in the Tab order: Delete closes the focused tab. */}
              <button
                type="button"
                className="tab-close"
                tabIndex={-1}
                aria-label={`Close ${t.title}`}
                onClick={() => requestClose(t.key)}
              >
                ×
              </button>
            </div>
          ))}
          {tabMenu && tabs.find((t) => t.key === tabMenu.key) && (() => {
            const t = tabs.find((x) => x.key === tabMenu.key) as Tab;
            const act = (f: () => void) => () => {
              closeTabMenu();
              f();
            };
            return (
              <div
                ref={tabMenuRef}
                className="menu tab-menu"
                role="menu"
                style={{ position: "fixed", left: tabMenu.x, top: tabMenu.y }}
                onKeyDown={(e) => menuKeyDown(e, closeTabMenu)}
              >
                {t.reconnect && (
                  <button
                    type="button"
                    role="menuitem"
                    title="Close this connection and open it again"
                    onClick={act(() => reconnectTab(t, true))}
                  >
                    Reconnect
                  </button>
                )}
                <button type="button" role="menuitem" onClick={act(() => setRenaming(t.key))}>
                  Rename…
                </button>
                {duplicateKind(t) && (
                  <button type="button" role="menuitem" onClick={act(() => duplicateTab(t))}>
                    Duplicate
                  </button>
                )}
                {t.terminalId !== undefined && ["local", "ssh", "serial", "telnet"].includes(t.kind) && (
                  <button
                    type="button"
                    role="menuitem"
                    onClick={act(() => patchTab(t.key, { command: { seq: performance.now(), action: "save" } }))}
                  >
                    Save output…
                  </button>
                )}
                {["local", "ssh", "serial", "telnet"].includes(t.kind) && (
                  <button
                    type="button"
                    role="menuitem"
                    disabled={moveBlocker(t) !== null}
                    title={moveBlocker(t) ?? "Open this terminal in its own window; it keeps running"}
                    onClick={act(() => moveToWindow(t))}
                  >
                    Move to new window
                  </button>
                )}
                <button type="button" role="menuitem" disabled={tabs.length < 2} onClick={act(() => closeOthers(t.key))}>
                  Close others
                </button>
                <button type="button" role="menuitem" onClick={act(() => requestClose(t.key))}>
                  Close
                </button>
              </div>
            );
          })()}
          <button type="button" className="tab-new" aria-label="New local terminal" title="New local terminal" onClick={() => openLocal()}>
            +
          </button>
        </div>
        {update && <UpdateToast info={update} onClose={() => setUpdate(null)} />}
        {notice && (
          <div className="notice" role="status">
            {notice}
            <button type="button" className="icon" aria-label="Dismiss" onClick={() => setNotice(null)}>
              ×
            </button>
          </div>
        )}
        <div className={`panes ${tiled ? "tiled" : ""}`}>
          {tabs.length === 0 && home}
          {tabs.map((t) => (
            <div
              key={t.key}
              id={`pane-${t.key}`}
              className="pane"
              hidden={tiled ? !inBroadcast(t.key) : t.key !== active}
              role="tabpanel"
              aria-labelledby={`tab-${t.key}`}
            >
              {t.kind === "home" ? (
                home
              ) : t.kind === "tools" ? (
                <NetworkTools dropped={toolsFolder} />
              ) : t.kind === "diff" && t.diff ? (
                <DiffPane left={t.diff.left} right={t.diff.right} />
              ) : t.kind === "editor" && t.edit ? (
                <EditorPane
                  terminalId={t.edit.terminalId}
                  dir={t.edit.dir}
                  name={t.edit.name}
                  active={t.key === active}
                  onDirty={(dirty) => {
                    if (dirty !== !!t.dirty) patchTab(t.key, { dirty });
                  }}
                />
              ) : t.kind === "files" ? (
                <FilesTab
                  tab={t}
                  onOpenTerminal={() => {
                    if (t.terminalId !== undefined) addTab(filesTabConnection(t.title), "ssh", splitTerminal(t.terminalId));
                  }}
                  panel={{
                    dropped: t.key === active ? dropped : null,
                    fileHover: t.key === active && fileHover,
                    onDroppedHandled: () => setDropped(null),
                    onClose: () => requestClose(t.key),
                    onEdit: (dir, name) => t.terminalId !== undefined && openEditor(t.terminalId, dir, name),
                    onCompare: (a, b) => t.terminalId !== undefined && openDiff(t.terminalId, a, b),
                    sudo: t.noShell ? undefined : { askPassword: () => askSudoPassword(t.title) },
                  }}
                />
              ) : t.kind === "rdp" && t.sessionId ? (
                <RdpViewer
                  sessionId={t.sessionId}
                  name={t.title}
                  keyboard={sessionById.get(t.sessionId)?.protocol === "vnc" ? "keysym" : "scancode"}
                  askPassword={(retry) =>
                    askPassword({
                      target: t.title,
                      kind: "password",
                      canSave,
                      retry: retry ?? (t.sessionId && sessionById.get(t.sessionId)?.hasSavedSecret ? "savedRejected" : null),
                    })
                  }
                  onPasswordSaved={(error) => {
                    refresh();
                    if (error) setNotice(`Connected, but the password was not saved: ${error}`);
                  }}
                  onClose={() => closeTab(t.key)}
                />
              ) : t.kind === "desktop" ? (
                <DesktopPane
                  info={t.desktop ?? null}
                  error={t.desktopError ?? null}
                  onClose={() => closeTab(t.key)}
                  onReopen={() => {
                    // Replacing `desktop` closes the previous client (see the effect above).
                    const s = t.sessionId ? sessionById.get(t.sessionId) : undefined;
                    if (s) void runDesktop(t.key, s);
                    else patchTab(t.key, { desktopError: "The saved session no longer exists." });
                  }}
                />
              ) : (
              <>
              <TerminalPaneHeader
                tab={t}
                tabs={tabs}
                now={now}
                broadcast={broadcast}
                recordingKey={recording?.key ?? null}
                onCancelReconnect={() => patchTab(t.key, { reconnectAt: undefined })}
                onForgetKey={() => setConfirmForget(t)}
                onSplit={(direction) => splitTab(t, direction)}
                onBroadcast={() => setBroadcastPicker(t.key)}
                onStopBroadcast={() => setBroadcast(null)}
                onToggleTiled={() => broadcast && setBroadcast({ ...broadcast, tiled: !broadcast.tiled })}
                onToggleLog={() => void toggleLog(t)}
                onToggleMacro={() => {
                  if (recording?.key === t.key) {
                    setMacroToSave(recording.recorder.steps);
                    setRecording(null);
                  } else {
                    setRecording({ key: t.key, recorder: new MacroRecorder() });
                  }
                }}
                onTogglePanel={(panel) => patchTab(t.key, togglePanel(t, panel))}
                onReconnect={() => reconnectTab(t, true)}
              />
              <div className="pane-body">
                <div className={`pane-terminals ${t.direction}`}>
                  <div className="pane-terminal">
                    <TerminalView
                      open={t.open}
                      active={t.key === active}
                      onReady={(id) => {
                        tabConnected(t.key, id);
                        void tunnels.restore(t.key, id);
                        if (t.startup) void writeTerminal(id, `${t.startup}\r`).catch(() => {});
                        if (settings.logSessions)
                          startLog(id, t.title).then(
                            (log) => patchTab(t.key, { log }),
                            (e) => setNotice(`Session log: ${isIpcError(e) ? e.message : String(e)}`),
                          );
                      }}
                      onFailed={(e) => {
                        patchTab(t.key, { ended: true });
                        onTabFailed(t, e);
                      }}
                      onExited={(payload) =>
                        patchTab(t.key, {
                          ended: true,
                          log: null,
                          // No exit status: the connection dropped, the shell did not exit.
                          reconnectAt:
                            t.kind === "ssh" && !payload.exit && t.reconnect && settings.autoReconnect
                              ? Date.now() + RECONNECT_DELAY_MS
                              : undefined,
                        })
                      }
                      settings={settingsFor(t.sessionId)}
                      theme={theme}
                      command={t.command}
                      label={t.title}
                      onNotice={setNotice}
                      onInput={(d) => mirrorInput(t.key, d)}
                      onActivity={() => patchTab(t.key, { activity: true })}
                      onMoved={() => closeTab(t.key)}
                      onFolder={(host, path) =>
                        setTabs((all) => {
                          // Reported with every prompt, mostly unchanged.
                          const was = all.find((x) => x.key === t.key)?.shellFolder;
                          // Another host: a nested ssh, whose paths mean nothing here.
                          if (was && (was.host !== host || was.path === path)) return all;
                          return patched(all, t.key, { shellFolder: { host, path } });
                        })
                      }
                    />
                  </div>
                  {t.terminalId !== undefined && t.splits.map((s) => (
                    <div key={s.key} className="pane-terminal split">
                      <button
                        type="button"
                        className="split-close icon"
                        aria-label="Close pane"
                        title="Close pane"
                        onClick={() => closeSplit(t.key, s.key)}
                      >
                        ×
                      </button>
                      <TerminalView
                        open={s.open}
                        active={t.key === active}
                        settings={settingsFor(t.sessionId)}
                        theme={theme}
                        focusOnOpen={!s.restored}
                        onFailed={
                          s.restored
                            ? (e) => {
                                closeSplit(t.key, s.key);
                                setNotice(`${t.title}: a split pane could not be opened again: ${isIpcError(e) ? e.message : String(e)}`);
                              }
                            : undefined
                        }
                      />
                    </div>
                  ))}
                </div>
                {t.snippetsOpen && t.terminalId !== undefined && !t.ended && (
                  <SnippetsPanel
                    terminalId={t.terminalId}
                    onClose={() => patchTab(t.key, { snippetsOpen: false })}
                    macrosVersion={macrosVersion}
                  />
                )}
                {t.tunnelsOpen && t.terminalId !== undefined && !t.ended && (
                  <TunnelsPanel terminalId={t.terminalId} onClose={() => patchTab(t.key, { tunnelsOpen: false })} />
                )}
                {t.filesOpen && t.terminalId !== undefined && !t.ended && (
                  <FilesPanel
                    terminalId={t.terminalId}
                    dropped={t.key === active ? dropped : null}
                    fileHover={t.key === active && fileHover}
                    onDroppedHandled={() => setDropped(null)}
                    onClose={() => patchTab(t.key, { filesOpen: false })}
                    onEdit={(dir, name) => t.terminalId !== undefined && openEditor(t.terminalId, dir, name)}
                    onCompare={(a, b) => t.terminalId !== undefined && openDiff(t.terminalId, a, b)}
                    connection={t.title}
                    sudo={t.kind === "ssh" ? { askPassword: () => askSudoPassword(t.title) } : undefined}
                    follow={{
                      on: !!t.followFolder,
                      folder: t.shellFolder?.path,
                      onToggle: () => patchTab(t.key, { followFolder: !t.followFolder }),
                      onSetup: () => {
                        if (t.terminalId !== undefined)
                          void writeTerminal(t.terminalId, `${FOLDER_REPORT_SETUP}\r`).catch(() => {});
                      },
                    }}
                  />
                )}
              </div>
              {settings.serverMonitor && t.kind === "ssh" && t.terminalId !== undefined && !t.ended && (
                <ServerMonitor terminalId={t.terminalId} active={t.key === active} />
              )}
              </>
              )}
            </div>
          ))}
        </div>
      </main>

      {sessionDialog && (
        <SessionDialog
          canSave={canSave}
          mode={sessionDialog.mode}
          initial={
            sessionDialog.mode === "edit"
              ? sessionDialog.session
              : sessionDialog.mode === "create"
                ? sessionDialog.prefill
                : undefined
          }
          editingId={sessionDialog.mode === "edit" ? sessionDialog.session.id : undefined}
          defaultFolder={sessionDialog.mode === "create" ? sessionDialog.folder : undefined}
          sessions={sessions}
          folders={folders}
          onSubmit={submitSession}
          onCancel={() => setSessionDialog(null)}
        />
      )}
      {userRequest && !passwordRequest && !legacyRequest && (
        <UserNameDialog key={userRequest.id} question={userRequest} onAnswer={answerUser} />
      )}
      {sharedQuestion && !passwordRequest && !legacyRequest && !userRequest && (
        <SharedSettingsDialog
          key={sharedQuestion.id}
          source={sharedQuestion}
          onAnswer={(allow) => answerShared(sharedQuestion, allow)}
        />
      )}
      {legacyRequest && !passwordRequest && (
        <LegacyAlgorithmsDialog key={legacyRequest.id} question={legacyRequest} onAnswer={answerLegacy} />
      )}
      {passwordRequest && (
        <PasswordDialog
          key={passwordRequest.id}
          target={passwordRequest.target}
          kind={passwordRequest.kind}
          canSave={passwordRequest.canSave}
          retry={passwordRequest.retry}
          onSubmit={answerPassword}
          onCancel={() => answerPassword(null)}
        />
      )}
      {authPrompt && (
        <AuthPromptDialog
          key={authPrompt.requestId}
          prompt={authPrompt}
          onAnswer={(answers) => answerAuth(authPrompt, answers)}
        />
      )}
      {localNetworkHelp && (
        <LocalNetworkDialog
          onClose={() => {
            // Later failures still say where to fix it in their message.
            localNetworkDismissed.current = true;
            setLocalNetworkHelp(false);
          }}
        />
      )}
      {currentPrompt && (
        <HostKeyDialog
          key={currentPrompt.requestId}
          prompt={currentPrompt}
          onAnswer={(a) => answerHostKey(currentPrompt, a)}
        />
      )}
      {unlockOpen && <UnlockDialog onClose={() => setUnlockOpen(false)} onReset={refresh} />}

      {macroToSave && (
        <MacroSaveDialog
          steps={macroToSave}
          onDiscard={() => setMacroToSave(null)}
          onSave={(name) => {
            createMacro({ name, steps: macroToSave }).then(
              () => {
                setMacroToSave(null);
                setMacrosVersion((v) => v + 1);
              },
              (e) => setNotice(`Macro: ${isIpcError(e) ? e.message : String(e)}`),
            );
          }}
        />
      )}

      {broadcastPicker !== null && tabs.find((t) => t.key === broadcastPicker) && (
        <BroadcastDialog
          source={tabs.find((t) => t.key === broadcastPicker)!}
          candidates={pickableTargets(tabs, broadcastPicker, broadcastGroup ?? [])}
          preselected={broadcastGroup ?? []}
          onCancel={() => {
            setBroadcastPicker(null);
            setBroadcastGroup(null);
          }}
          onStart={(targets, tiled) => {
            broadcastQueues.current.clear();
            setBroadcast({ source: broadcastPicker, targets, tiled });
            setBroadcastPicker(null);
            setBroadcastGroup(null);
          }}
        />
      )}
      {serialOpen && (
        <SerialDialog
          onCancel={() => setSerialOpen(false)}
          onOpen={(config) => {
            setSerialOpen(false);
            addTab(`${config.path.split("/").pop()} ${serialSummary(config)}`, "serial", openSerial(config));
          }}
        />
      )}
      {settingsOpen && (
        <SettingsDialog
          initial={settings}
          shells={shells}
          secretsAvailable={info?.secretsAvailable ?? false}
          portable={info?.portable ?? false}
          windows={info?.platform?.startsWith("windows") ?? false}
          onSecretsReset={refresh}
          onCancel={() => {
            setSettingsOpen(false);
            refreshMaster();
          }}
          onSave={async (next) => {
            await saveSettings(next);
            setSettings(next);
            setSettingsOpen(false);
          }}
        />
      )}
      {transferMode && (
        <TransferSessionsDialog
          mode={transferMode}
          folder={transferMode === "export" ? exportFolder : undefined}
          onCancel={() => {
            setTransferMode(null);
            setExportFolder(undefined);
          }}
          onDone={(summary) => {
            setTransferMode(null);
            setExportFolder(undefined);
            setNotice(summary);
            refresh();
          }}
        />
      )}
      {importing && (
        <ImportDialog
          onCancel={() => setImporting(false)}
          onDone={(summary) => {
            setImporting(false);
            setNotice(summary);
            refresh();
          }}
        />
      )}
      {confirmForget?.changedKey && (
        <Dialog
          title="Remove the recorded host key?"
          tone="warning"
          onCancel={() => setConfirmForget(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmForget(null)}>
                Cancel
              </button>
              <button type="button" className="danger" onClick={() => void forget(confirmForget)}>
                Remove key
              </button>
            </>
          }
        >
          <p>
            Only do this if you have confirmed with the administrator of{" "}
            <strong>{confirmForget.changedKey.host}</strong> that its key was replaced.
          </p>
          <dl className="fingerprint">
            <dt>Presented</dt>
            <dd><code>{confirmForget.changedKey.presented}</code></dd>
            {confirmForget.changedKey.known.map((k) => (
              <Fragment key={k}>
                <dt>Recorded</dt>
                <dd><code>{k}</code></dd>
              </Fragment>
            ))}
          </dl>
          <p className="hint">After removing it, reconnect: you will be asked to verify the new key.</p>
        </Dialog>
      )}
      {paletteOpen && (
        <CommandPalette
          onClose={() => setPaletteOpen(false)}
          typed={(q) => {
            const t = parseTypedConnection(q);
            if (!t) return [];
            return [
              {
                id: "typed-connection",
                label: `Connect: ${q.trim()}`,
                detail: t.protocol === "ssh" && !t.mosh && !t.filesOnly ? "SSH, not saved" : "opens New session",
                group: "Actions",
                run: () => connectTyped(t),
              },
            ];
          }}
          items={[
            ...tabs.map(
              (t): PaletteItem => ({ id: `tab-${t.key}`, label: t.title, detail: t.kind, group: "Tabs", run: () => setActive(t.key) }),
            ),
            ...sessions.map(
              (s): PaletteItem => ({
                id: `ses-${s.id}`,
                label: s.name,
                detail: `${targetLabel(s)}${s.folder ? ` · ${s.folder}` : ""}${(s.tags ?? []).map((x) => ` #${x}`).join("")}`,
                group: "Sessions",
                run: () => openSaved(s),
              }),
            ),
            ...(
              [
                ["New local terminal", () => openLocal()],
                ["Quick connect…", () => setSessionDialog({ mode: "quick" })],
                ["New session…", () => setSessionDialog({ mode: "create" })],
                ["Serial console…", () => setSerialOpen(true)],
                ["SSH keys…", () => setKeysOpen(true)],
                ["Settings…", () => setSettingsOpen(true)],
                ["About Termalith", () => setAboutOpen(true)],
                ["Import ~/.ssh/config…", () => setImporting(true)],
                ["Import sessions…", () => setTransferMode("import")],
                ["Export sessions…", () => setTransferMode("export")],
              ] as const
            ).map(([label, run]): PaletteItem => ({ id: `act-${label}`, label, group: "Actions", run })),
          ]}
        />
      )}
      {aboutOpen && <AboutDialog info={info} onClose={() => setAboutOpen(false)} />}
      {crashes.length > 0 && (
        <CrashNotice
          reports={crashes}
          onDismiss={() => {
            void dismissCrashReports(crashes.map((c) => c.id)).catch(() => {});
            setCrashes([]);
          }}
        />
      )}
      {keysOpen && (
        <KeysDialog
          targets={tabs
            .filter((t) => t.kind === "ssh" && t.terminalId !== undefined && !t.ended)
            .map((t) => ({ terminalId: t.terminalId as TerminalId, title: t.title }))}
          onClose={() => setKeysOpen(false)}
        />
      )}
      {confirmDiscard && (
        <Dialog
          title="Discard unsaved changes?"
          tone="warning"
          onCancel={() => setConfirmDiscard(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmDiscard(null)}>
                Keep editing
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  closeTab(confirmDiscard.key);
                  setConfirmDiscard(null);
                }}
              >
                Discard
              </button>
            </>
          }
        >
          <p>
            <strong>{confirmDiscard.title}</strong> has changes that were not saved to the server.
          </p>
        </Dialog>
      )}
      {confirmQuit !== null && (
        <Dialog
          title="Quit Termalith?"
          onCancel={() => setConfirmQuit(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmQuit(null)}>
                Keep open
              </button>
              <button type="button" className="danger" onClick={() => void quitApp()}>
                Quit
              </button>
            </>
          }
        >
          <p>
            {confirmQuit === 1 ? "One connection is" : `${confirmQuit} connections are`} still open. Quitting ends{" "}
            {confirmQuit === 1 ? "it" : "them"}.
          </p>
          <p className="hint">You can turn this question off in Settings → Terminal.</p>
        </Dialog>
      )}
      {confirmOthers !== null && (
        <Dialog
          title="Close the other tabs?"
          onCancel={() => setConfirmOthers(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmOthers(null)}>
                Keep open
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  setConfirmOthers(null);
                  closeOthers(confirmOthers, true);
                }}
              >
                Close others
              </button>
            </>
          }
        >
          <p>{othersText(closeOthersPlan(tabs, confirmOthers, true).connected)}</p>
          <p className="hint">You can turn this question off in Settings → Terminal.</p>
        </Dialog>
      )}
      {confirmOpen && (
        <Dialog
          title={`Open ${confirmOpen.sessions.length} sessions?`}
          tone="warning"
          onCancel={() => setConfirmOpen(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmOpen(null)}>
                Cancel
              </button>
              <button
                type="button"
                className="primary"
                onClick={() => {
                  setConfirmOpen(null);
                  openAll(confirmOpen.sessions, confirmOpen.broadcast, true);
                }}
              >
                Open {confirmOpen.sessions.length}
              </button>
            </>
          }
        >
          <p>
            Each session opens in its own tab and logs in to its server at once. Sessions without a saved password ask
            for it one after another.
          </p>
        </Dialog>
      )}
      {confirmClose && (
        <Dialog
          title="Close the connection?"
          onCancel={() => setConfirmClose(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmClose(null)}>
                Keep open
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  closeTab(confirmClose.key);
                  setConfirmClose(null);
                }}
              >
                Close tab
              </button>
            </>
          }
        >
          <p>
            <strong>{confirmClose.title}</strong> is still connected. Closing the tab ends the connection.
          </p>
          <p className="hint">You can turn this question off in Settings → Terminal.</p>
        </Dialog>
      )}
      {bulkEdit && (
        <BulkEditDialog
          sessions={bulkEdit}
          folders={allFolderPaths(sessions, folders)}
          onCancel={() => setBulkEdit(null)}
          onApply={async (changes) => {
            const failed: string[] = [];
            for (const s of bulkEdit) {
              try {
                await updateSession(s.id, applyBulk(s, changes));
              } catch (e) {
                failed.push(`${s.name}: ${isIpcError(e) ? e.message : String(e)}`);
              }
            }
            refresh();
            if (failed.length === 0) {
              setBulkEdit(null);
              setNotice(`${bulkEdit.length} sessions changed.`);
            }
            return failed;
          }}
        />
      )}
      {bulkDelete && (
        <Dialog
          title={`Delete ${bulkDelete.length} sessions?`}
          tone="warning"
          onCancel={() => setBulkDelete(null)}
          actions={
            <>
              <button type="button" onClick={() => setBulkDelete(null)}>
                Cancel
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  const list = bulkDelete;
                  setBulkDelete(null);
                  void Promise.allSettled(list.map((s) => deleteSession(s.id))).then((results) => {
                    const bad = results.filter((r) => r.status === "rejected").length;
                    refresh();
                    setNotice(bad ? `${list.length - bad} deleted, ${bad} could not be deleted.` : `${list.length} sessions deleted.`);
                  });
                }}
              >
                Delete {bulkDelete.length}
              </button>
            </>
          }
        >
          <p>
            {bulkDelete
              .slice(0, 8)
              .map((s) => s.name)
              .join(", ")}
            {bulkDelete.length > 8 ? ` and ${bulkDelete.length - 8} more` : ""} will be deleted, with their saved
            passwords. This cannot be undone.
          </p>
        </Dialog>
      )}
      {confirmDelete && (
        <Dialog
          title="Delete session?"
          onCancel={() => setConfirmDelete(null)}
          actions={
            <>
              <button type="button" onClick={() => setConfirmDelete(null)}>
                Cancel
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  const s = confirmDelete;
                  setConfirmDelete(null);
                  deleteSession(s.id).then(refresh, (e) => setNotice(String(e?.message ?? e)));
                }}
              >
                Delete
              </button>
            </>
          }
        >
          <p>
            Delete <strong>{confirmDelete.name}</strong>? Its saved password, if any, is removed from
            the system keychain. Open terminals stay connected.
          </p>
        </Dialog>
      )}
    </div>
  );
}
