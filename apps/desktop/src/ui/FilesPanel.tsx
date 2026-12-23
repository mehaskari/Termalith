import { type RefObject, memo, useCallback, useEffect, useRef, useState } from "react";
import {
  type DroppedFile,
  type RemoteEntry,
  type TerminalId,
  type TransferEvent,
  cancelTransfer,
  pauseTransfer,
  isIpcError,
  retryTransfer,
  sftpDelete,
  sftpDownload,
  sftpMkdir,
  sftpChmod,
  sftpRename,
  sftpHome,
  sftpList,
  sftpSudoStart,
  sftpSudoStop,
  sftpUpload,
} from "../terminal/api";
import { useHandlers } from "../app/useHandlers";
import { Dialog } from "./Dialog";
import { Latest } from "./latest";
import { focusFirstItem, menuKeyDown } from "./menuKeys";
import { TransferHistory } from "./TransferHistory";
import { formatSize, joinRemote, parentRemote, percent } from "./paths";
import { PermissionsDialog } from "./PermissionsDialog";
import { modeOctal, modeString } from "./permissions";

type FileOp =
  | { kind: "mkdir" }
  | { kind: "rename"; entry: RemoteEntry }
  | { kind: "chmod"; entry: RemoteEntry; mode: number }
  | { kind: "delete"; entry: RemoteEntry };

/** Asks for a file or folder name (validated again by the backend). */
function NameDialog(props: { title: string; initial: string; action: string; onSubmit: (name: string) => Promise<void>; onCancel: () => void }) {
  const [name, setName] = useState(props.initial);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const trimmed = name.trim();
  const invalid = !trimmed || trimmed === "." || trimmed === ".." || /[/\\]/.test(trimmed);
  return (
    <Dialog
      title={props.title}
      onCancel={props.onCancel}
      actions={
        <>
          <button type="button" onClick={props.onCancel}>
            Cancel
          </button>
          <button type="submit" form="name-form" className="primary" disabled={invalid || busy}>
            {props.action}
          </button>
        </>
      }
    >
      <form
        id="name-form"
        className="stack"
        onSubmit={(e) => {
          e.preventDefault();
          if (invalid) return;
          setBusy(true);
          props.onSubmit(trimmed).catch((err) => {
            setError(message(err));
            setBusy(false);
          });
        }}
      >
        <input
          autoFocus
          value={name}
          spellCheck={false}
          autoCapitalize="off"
          aria-label="Name"
          onChange={(e) => setName(e.target.value)}
          onFocus={(e) => {
            // Select the name without its extension, like file managers do.
            const dot = e.target.value.lastIndexOf(".");
            e.target.setSelectionRange(0, dot > 0 ? dot : e.target.value.length);
          }}
        />
        {invalid && trimmed && <p className="hint">A name cannot contain / or \\.</p>}
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
      </form>
    </Dialog>
  );
}

interface Transfer {
  id: number | null;
  key: number;
  direction: "down" | "up";
  name: string;
  transferred: number;
  total: number | null;
  state: "queued" | "running" | "retrying" | "done" | "failed" | "cancelled" | "paused";
  detail?: string;
  /** Uploads: the folder they go to. */
  dir?: string;
  /** The backend can run it again (failed transiently, or cancelled). */
  retryable?: boolean;
}

interface Props {
  terminalId: TerminalId;
  /** Files dropped on the window while this panel is visible. */
  dropped: DroppedFile[] | null;
  /** Files are being dragged over the window. */
  fileHover?: boolean;
  onDroppedHandled: () => void;
  onClose: () => void;
  /** Open a remote file in the built-in editor. */
  onEdit: (dir: string, name: string) => void;
  /** Compare two remote files (the first was picked with "Compare…"). */
  onCompare?: (a: { dir: string; name: string }, b: { dir: string; name: string }) => void;
  /** Connection label recorded in the transfer history. */
  connection?: string;
  /** SSH only: browse as root through sudo; asks for the sudo password when needed. */
  sudo?: { askPassword: () => Promise<string | null> };
  /** Present on a panel beside a terminal: following that terminal's folder. */
  follow?: {
    on: boolean;
    /** The terminal's folder, once its shell has reported one. */
    folder?: string;
    onToggle: () => void;
    /** Types the one-line setup into the terminal. */
    onSetup: () => void;
  };
}

/** Uploads finishing within this time refresh the folder together. */
const REFRESH_DELAY_MS = 400;

let transferKey = 1;

function message(e: unknown): string {
  return isIpcError(e) ? e.message : String(e);
}

type FileAction = "download" | "rename" | "chmod" | "delete" | "compare" | "compareWith";

/** What a file row asks the panel to do; the same object on every render. */
interface FileListHandlers {
  enter: (e: RemoteEntry) => void;
  edit: (e: RemoteEntry) => void;
  download: (e: RemoteEntry) => void;
  toggleMenu: (e: RemoteEntry, button: HTMLButtonElement) => void;
  closeMenu: () => void;
  pick: (e: RemoteEntry, action: FileAction) => void;
  key: (e: React.KeyboardEvent<HTMLUListElement>) => void;
}

const FileRow = memo(function FileRow({
  e,
  menuOpen,
  menuRef,
  compareWith,
  canCompare,
  on,
}: {
  e: RemoteEntry;
  menuOpen: boolean;
  menuRef: RefObject<HTMLSpanElement | null>;
  /** The file picked with "Compare…", when it is another one. */
  compareWith: string | null;
  canCompare: boolean;
  on: FileListHandlers;
}) {
  return (
    <li className={menuOpen ? "menu-open" : undefined}>
      {e.kind === "dir" ? (
        <button
          type="button"
          className="file-row dir"
          aria-label={`Folder ${e.name}`}
          onClick={() => on.enter(e)}
        >
          <span className="file-icon" aria-hidden="true">▸</span>
          <span className="file-name">{e.name}</span>
          {e.permissions != null && (
            <span className="file-mode" title={`Permissions ${modeOctal(e.permissions)}`}>
              {modeString(e.permissions)}
            </span>
          )}
        </button>
      ) : (
        <div className="file-row">
          <span className="file-icon" aria-hidden="true">{e.kind === "symlink" ? "↪" : "·"}</span>
          <span className="file-name" title={e.name}>{e.name}</span>
          {e.permissions != null && (
            <span className="file-mode" title={`Permissions ${modeOctal(e.permissions)}`}>
              {modeString(e.permissions)}
            </span>
          )}
          <span className="file-size">{formatSize(e.size)}</span>
          {e.kind === "file" && (
            <button type="button" className="icon" title={`Edit ${e.name}`} aria-label={`Edit ${e.name}`}
              onClick={() => on.edit(e)}>
              ✎
            </button>
          )}
          {e.kind === "file" && (
            <button type="button" className="icon" title={`Download ${e.name}`} aria-label={`Download ${e.name}`}
              onClick={() => on.download(e)}>
              ↓
            </button>
          )}
        </div>
      )}
      <span className="file-menu">
        <button type="button" className="icon" aria-label={`More actions for ${e.name}`} title="More"
          aria-haspopup="menu" aria-expanded={menuOpen}
          onClick={(ev) => on.toggleMenu(e, ev.currentTarget)}>
          ⋯
        </button>
        {menuOpen && (
          <span className="menu" role="menu" ref={menuRef} onKeyDown={(ev) => menuKeyDown(ev, on.closeMenu)}>
            {e.kind === "dir" && (
              <button type="button" role="menuitem" onClick={() => on.pick(e, "download")}>
                Download folder
              </button>
            )}
            <button type="button" role="menuitem" onClick={() => on.pick(e, "rename")}>
              Rename…
            </button>
            {e.permissions != null && (
              <button type="button" role="menuitem" onClick={() => on.pick(e, "chmod")}>
                Permissions…
              </button>
            )}
            {canCompare && e.kind === "file" && (
              compareWith !== null ? (
                <button type="button" role="menuitem" onClick={() => on.pick(e, "compareWith")}>
                  Compare with {compareWith}
                </button>
              ) : (
                <button type="button" role="menuitem" onClick={() => on.pick(e, "compare")}>
                  Compare…
                </button>
              )
            )}
            <button type="button" role="menuitem" className="danger" onClick={() => on.pick(e, "delete")}>
              Delete…
            </button>
          </span>
        )}
      </span>
    </li>
  );
});

/** Rows added per frame in large folders. */
const ROW_CHUNK = 300;

/**
 * The files of a folder. Rendered only when the list itself changes, not for
 * transfer progress or typing, and in chunks: folders can hold thousands.
 */
const FileList = memo(function FileList({
  entries,
  path,
  loading,
  failed,
  menuFor,
  menuRef,
  compareBase,
  canCompare,
  on,
}: {
  entries: RemoteEntry[];
  path: string | null;
  loading: boolean;
  failed: boolean;
  menuFor: string | null;
  menuRef: RefObject<HTMLSpanElement | null>;
  compareBase: { dir: string; name: string } | null;
  canCompare: boolean;
  on: FileListHandlers;
}) {
  // The limit belongs to one folder; its refresh keeps every row drawn.
  const [drawn, setDrawn] = useState<{ path: string | null; limit: number }>({ path, limit: ROW_CHUNK });
  const limit = drawn.path === path ? drawn.limit : ROW_CHUNK;
  useEffect(() => {
    if (limit >= entries.length) return;
    const frame = requestAnimationFrame(() => setDrawn({ path, limit: limit + ROW_CHUNK }));
    return () => cancelAnimationFrame(frame);
  }, [limit, entries.length, path]);
  return (
    <ul
      className="files-list remote-files"
      aria-busy={loading}
      aria-label={path ? `Files in ${path} (Alt+Up or Backspace: parent folder)` : "Files"}
      onKeyDown={on.key}
    >
      {entries.slice(0, limit).map((e) => (
        <FileRow
          key={e.name}
          e={e}
          menuOpen={menuFor === e.name}
          menuRef={menuRef}
          compareWith={compareBase && !(compareBase.dir === path && compareBase.name === e.name) ? compareBase.name : null}
          canCompare={canCompare}
          on={on}
        />
      ))}
      {!loading && path && entries.length === 0 && !failed && <li className="files-empty">Empty folder</li>}
    </ul>
  );
});

export function FilesPanel({
  sudo,
  terminalId,
  dropped,
  fileHover,
  onDroppedHandled,
  onClose,
  onEdit,
  onCompare,
  connection,
  follow,
}: Props) {
  const [showHistory, setShowHistory] = useState(false);
  /** Browsing as root through sudo (SSH). */
  const [root, setRoot] = useState(false);
  const [rootBusy, setRootBusy] = useState(false);
  const [compareBase, setCompareBase] = useState<{ dir: string; name: string } | null>(null);
  const [path, setPath] = useState<string | null>(null);
  const [pathInput, setPathInput] = useState("");
  const [entries, setEntries] = useState<RemoteEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [op, setOp] = useState<FileOp | null>(null);
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const menuRef = useRef<HTMLSpanElement>(null);
  /** The ⋯ button that opened the menu; focus returns to it. */
  const menuOpener = useRef<HTMLButtonElement | null>(null);
  const closeMenu = () => {
    setMenuFor(null);
    menuOpener.current?.focus();
  };
  useEffect(() => {
    if (menuFor !== null) focusFirstItem(menuRef.current);
  }, [menuFor]);

  /** Up/Down move between rows, Alt+Up or Backspace opens the parent folder. */
  const listKey = (e: React.KeyboardEvent<HTMLUListElement>) => {
    const target = e.target as HTMLElement;
    if (target.closest(".menu")) return;
    if ((e.key === "ArrowUp" && e.altKey) || e.key === "Backspace") {
      if (path && parentRemote(path) !== path) {
        e.preventDefault();
        void load(parentRemote(path));
      }
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const rows = [...e.currentTarget.querySelectorAll<HTMLLIElement>(":scope > li")];
    const i = rows.findIndex((r) => r.contains(target));
    const next = rows[e.key === "ArrowDown" ? i + 1 : i - 1];
    const focusable = next?.querySelector<HTMLElement>("button:not(:disabled)");
    if (focusable) {
      e.preventDefault();
      focusable.focus();
    }
  };

  useEffect(() => {
    if (menuFor === null) return;
    const close = (e: MouseEvent) => {
      if (!(e.target as Element).closest?.(".file-menu")) setMenuFor(null);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menuFor]);

  async function runOp(f: () => Promise<void>) {
    await f();
    setOp(null);
    if (path) await load(path);
  }

  const loads = useRef(new Latest());
  /** The folder shown, for events that arrive after the user moved on. */
  const shownPath = useRef<string | null>(null);
  const load = useCallback(
    async (p: string) => {
      const counts = loads.current.start();
      setLoading(true);
      setError(null);
      try {
        const list = await sftpList(terminalId, p);
        if (!counts()) return;
        setEntries(list);
        setPath(p);
        setPathInput(p);
        shownPath.current = p;
      } catch (e) {
        if (counts()) setError(message(e));
      } finally {
        if (counts()) setLoading(false);
      }
    },
    [terminalId],
  );

  /**
   * Shows new files after uploads into `dir`, if that folder is still open.
   * Many files finishing together list the folder once, and a path being
   * typed stays.
   */
  const refreshTimer = useRef<number | undefined>(undefined);
  const refreshSoon = (dir: string) => {
    if (refreshTimer.current !== undefined) return;
    refreshTimer.current = window.setTimeout(() => {
      refreshTimer.current = undefined;
      if (shownPath.current !== dir) return;
      const counts = loads.current.join();
      sftpList(terminalId, dir).then(
        (list) => counts() && setEntries(list),
        () => {},
      );
    }, REFRESH_DELAY_MS);
  };
  useEffect(() => () => window.clearTimeout(refreshTimer.current), []);

  useEffect(() => {
    sftpHome(terminalId).then(load, (e) => setError(message(e)));
  }, [terminalId, load]);

  const followed = follow?.on ? follow.folder : undefined;
  useEffect(() => {
    if (followed) void load(followed);
  }, [followed, load]);

  const update = (key: number, patch: Partial<Transfer>) =>
    setTransfers((ts) => ts.map((t) => (t.key === key ? { ...t, ...patch } : t)));

  const onEvent = (key: number, uploadDir?: string) => (e: TransferEvent) => {
    switch (e.kind) {
      case "queued":
        update(key, { state: "queued" });
        break;
      case "progress":
        update(key, { state: "running", transferred: e.transferred, total: e.total });
        break;
      case "retrying":
        update(key, { state: "retrying", transferred: 0, detail: `${e.message} (retry ${e.attempt} of ${e.max})` });
        break;
      case "done":
        update(key, { state: "done", detail: e.destination });
        if (uploadDir) refreshSoon(uploadDir);
        break;
      case "failed":
        update(key, { state: "failed", detail: e.message, retryable: e.retryable });
        break;
      case "cancelled":
        update(key, { state: "cancelled", retryable: true });
        break;
      case "paused":
        update(key, { state: "paused", retryable: true });
        break;
    }
  };

  function retry(t: Transfer) {
    if (t.id === null) return;
    // A paused download continues where it stopped.
    const transferred = t.state === "paused" ? t.transferred : 0;
    update(t.key, { state: "running", transferred, detail: undefined, retryable: false });
    retryTransfer(t.id, onEvent(t.key, t.dir)).then(
      (id) => update(t.key, { id }),
      (e) => update(t.key, { state: "failed", detail: message(e), retryable: false }),
    );
  }

  function download(entry: RemoteEntry) {
    if (!path) return;
    const key = transferKey++;
    const folder = entry.kind === "dir";
    setTransfers((ts) => [
      {
        id: null,
        key,
        direction: "down",
        name: folder ? `${entry.name}/` : entry.name,
        transferred: 0,
        total: folder ? null : entry.size,
        state: "running",
      },
      ...ts,
    ]);
    sftpDownload(terminalId, path, entry.name, folder ? null : entry.size, onEvent(key), connection, folder).then(
      (r) => update(key, { id: r.id }),
      (e) => update(key, { state: "failed", detail: message(e) }),
    );
  }

  // Upload files and folders dropped onto the window into the current
  // directory (waits for the first listing if it is still loading).
  useEffect(() => {
    if (!dropped || !path) return;
    for (const f of dropped) {
      const key = transferKey++;
      const name = f.folder ? `${f.name}/` : f.name;
      setTransfers((ts) => [
        { id: null, key, direction: "up", name, transferred: 0, total: f.size, state: "running", dir: path },
        ...ts,
      ]);
      sftpUpload(terminalId, f.token, path, onEvent(key, path), connection).then(
        (id) => update(key, { id }),
        (e) => update(key, { state: "failed", detail: message(e) }),
      );
    }
    onDroppedHandled();
    // onEvent/load capture `path`; re-running on their identity is unwanted.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dropped, path === null]);

  const listHandlers = useHandlers<FileListHandlers>({
    enter: (e) => path && void load(joinRemote(path, e.name)),
    edit: (e) => path && onEdit(path, e.name),
    download,
    toggleMenu: (e, button) => {
      menuOpener.current = button;
      setMenuFor(menuFor === e.name ? null : e.name);
    },
    closeMenu,
    pick: (e, action) => {
      setMenuFor(null);
      if (action === "download") download(e);
      else if (action === "chmod") setOp({ kind: "chmod", entry: e, mode: e.permissions ?? 0 });
      else if (action === "rename" || action === "delete") setOp({ kind: action, entry: e });
      else if (!path) return;
      else if (action === "compare") setCompareBase({ dir: path, name: e.name });
      else if (compareBase) {
        onCompare?.(compareBase, { dir: path, name: e.name });
        setCompareBase(null);
      }
    },
    key: listKey,
  });

  async function toggleRoot() {
    if (!sudo) return;
    setRootBusy(true);
    try {
      if (root) {
        await sftpSudoStop(terminalId);
        setRoot(false);
      } else {
        try {
          await sftpSudoStart(terminalId, null);
        } catch (e) {
          if (!isIpcError(e) || e.code !== "password_required") throw e;
          const password = await sudo.askPassword();
          if (password === null) return;
          await sftpSudoStart(terminalId, password);
        }
        setRoot(true);
      }
      if (path) await load(path);
    } catch (e) {
      setError(message(e));
    } finally {
      setRootBusy(false);
    }
  }

  return (
    <section className={fileHover ? "files-panel drop-target" : "files-panel"} aria-label="Remote files">
      {fileHover && path && (
        <div className="drop-hint" aria-hidden="true">
          Drop to upload into <strong>{path}</strong>
        </div>
      )}
      <header className="files-head">
        <button type="button" className="icon" title="Parent folder" aria-label="Parent folder"
          disabled={!path || parentRemote(path) === path} onClick={() => path && void load(parentRemote(path))}>
          ↑
        </button>
        <form
          className="files-path"
          onSubmit={(e) => {
            e.preventDefault();
            if (pathInput.trim()) void load(pathInput.trim());
          }}
        >
          <input value={pathInput} onChange={(e) => setPathInput(e.target.value)} aria-label="Remote path" spellCheck={false} />
        </form>
        {follow && (
          <button type="button" className="icon" title="Follow the terminal's folder" aria-label="Follow the terminal's folder"
            aria-pressed={follow.on} onClick={follow.onToggle}>
            ⇣
          </button>
        )}
        {sudo && (
          <button
            type="button"
            className={root ? "files-root on" : "files-root"}
            title={root ? "Browsing as root (sudo). Click to go back to your user." : "Browse as root (sudo)"}
            aria-pressed={root}
            disabled={rootBusy}
            onClick={() => void toggleRoot()}
          >
            root
          </button>
        )}
        <button type="button" className="icon" title="Transfer history" aria-label="Transfer history" aria-pressed={showHistory}
          onClick={() => setShowHistory((v) => !v)}>
          ⏱
        </button>
        <button type="button" className="icon" title="New folder" aria-label="New folder" disabled={!path}
          onClick={() => setOp({ kind: "mkdir" })}>
          +
        </button>
        <button type="button" className="icon" title="Refresh" aria-label="Refresh" disabled={!path}
          onClick={() => path && void load(path)}>
          ⟳
        </button>
        <button type="button" className="icon" title="Close files" aria-label="Close files" onClick={onClose}>
          ×
        </button>
      </header>

      {compareBase && (
        <p className="files-compare">
          Comparing <code>{compareBase.name}</code>: choose “Compare with …” on another file.
          <button type="button" className="link" onClick={() => setCompareBase(null)}>Cancel</button>
        </p>
      )}
      {follow?.on && !follow.folder && (
        <p className="files-compare">
          This shell does not report its folder. Termalith can type one line into the terminal so that bash or
          zsh does, until the shell exits. Nothing on the server is changed.
          <button type="button" className="link" onClick={follow.onSetup}>Type it</button>
          <button type="button" className="link" onClick={follow.onToggle}>Cancel</button>
        </p>
      )}
      {showHistory && <TransferHistory />}
      {error && <p className="files-error" role="alert">{error}</p>}
      <FileList
        entries={entries}
        path={path}
        loading={loading}
        failed={error !== null}
        menuFor={menuFor}
        menuRef={menuRef}
        compareBase={compareBase}
        canCompare={!!onCompare}
        on={listHandlers}
      />

      <p className="files-hint">Drop files or folders onto the window to upload them here. Downloads go to your Downloads folder.</p>

      {transfers.length > 0 && (
        <ul className="transfers" aria-label="Transfers">
          {transfers.map((t) => {
            const pct = percent(t.transferred, t.total);
            return (
              <li key={t.key} className={`transfer ${t.state}`}>
                <div className="transfer-line">
                  <span aria-hidden="true">{t.direction === "down" ? "↓" : "↑"}</span>
                  <span className="file-name" title={t.name}>{t.name}</span>
                  {t.direction === "down" && t.state === "running" && t.id !== null && (
                    <button type="button" className="icon" aria-label={`Pause ${t.name}`} title="Pause"
                      onClick={() => t.id !== null && void pauseTransfer(t.id)}>
                      ⏸
                    </button>
                  )}
                  {t.state === "paused" && t.id !== null && (
                    <button type="button" className="icon" aria-label={`Resume ${t.name}`} title="Resume"
                      onClick={() => retry(t)}>
                      ▶
                    </button>
                  )}
                  {t.state === "paused" && t.id !== null && (
                    <button type="button" className="icon" aria-label={`Cancel ${t.name}`} title="Cancel"
                      onClick={() => {
                        // Drops the partial file; ↻ then starts from the beginning.
                        if (t.id !== null) void cancelTransfer(t.id);
                        update(t.key, { state: "cancelled", transferred: 0, retryable: true });
                      }}>
                      ×
                    </button>
                  )}
                  {t.retryable && t.id !== null && (t.state === "failed" || t.state === "cancelled") && (
                    <button type="button" className="icon" aria-label={`Retry ${t.name}`} title="Retry"
                      onClick={() => retry(t)}>
                      ↻
                    </button>
                  )}
                  {(t.state === "running" || t.state === "queued" || t.state === "retrying") && t.id !== null && (
                    <button type="button" className="icon" aria-label={`Cancel ${t.name}`} title="Cancel"
                      onClick={() => t.id !== null && void cancelTransfer(t.id)}>
                      ×
                    </button>
                  )}
                </div>
                {t.state === "running" && (
                  <progress max={100} value={pct ?? undefined} aria-label={`${t.name} progress`} />
                )}
                {t.state === "running" && pct === null && (
                  // A folder's size is not known up front: show what arrived.
                  <span className="transfer-detail">{formatSize(t.transferred)} so far</span>
                )}
                {t.state !== "running" && (
                  <span className="transfer-detail" title={t.detail}>
                    {t.state === "done"
                      ? t.direction === "down"
                        ? `Saved to ${t.detail}`
                        : "Uploaded"
                      : t.state === "cancelled"
                        ? "Cancelled"
                        : t.state === "paused"
                          ? `Paused at ${formatSize(t.transferred)}`
                        : t.state === "queued"
                          ? "Waiting for a free slot…"
                          : t.detail}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {op?.kind === "mkdir" && path && (
        <NameDialog
          title="New folder"
          initial=""
          action="Create"
          onCancel={() => setOp(null)}
          onSubmit={(name) => runOp(() => sftpMkdir(terminalId, path, name))}
        />
      )}
      {op?.kind === "rename" && path && (
        <NameDialog
          title={`Rename ${op.entry.name}`}
          initial={op.entry.name}
          action="Rename"
          onCancel={() => setOp(null)}
          onSubmit={(name) =>
            name === op.entry.name ? Promise.resolve(setOp(null)) : runOp(() => sftpRename(terminalId, path, op.entry.name, name))
          }
        />
      )}
      {op?.kind === "chmod" && path && (
        <PermissionsDialog
          name={op.entry.name}
          folder={op.entry.kind === "dir"}
          mode={op.mode}
          onCancel={() => setOp(null)}
          onSubmit={(mode) => runOp(() => sftpChmod(terminalId, path, op.entry.name, mode))}
        />
      )}
      {op?.kind === "delete" && path && (
        <Dialog
          title={`Delete ${op.entry.name}?`}
          tone="warning"
          onCancel={() => setOp(null)}
          actions={
            <>
              <button type="button" onClick={() => setOp(null)}>
                Cancel
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => runOp(() => sftpDelete(terminalId, path, op.entry.name)).catch((e) => {
                  setOp(null);
                  setError(message(e));
                })}
              >
                Delete
              </button>
            </>
          }
        >
          <p>
            {op.entry.kind === "dir"
              ? "The folder is deleted only if it is empty."
              : "The file is deleted on the server. This cannot be undone."}
          </p>
        </Dialog>
      )}
    </section>
  );
}
