import { type ReactElement, memo, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import type { SessionIcon, SessionRecord } from "../terminal/api";
import { useHandlers } from "../app/useHandlers";
import { Dialog } from "./Dialog";
import { Icon, type LinkState, LinkLight, ProtocolBadge } from "./icons";
import { focusFirstItem, menuKeyDown, menuPoint } from "./menuKeys";
import { MoveDialog } from "./MoveDialog";
import { IconPicker, SessionIconGlyph } from "./sessionIcons";
import {
  type FolderNode,
  allFolderPaths,
  allSessions,
  authLabel,
  buildTree,
  filterSessions,
  folderDropPath,
  folderPath,
  joinFolder,
  moveTargets,
  normalizeFolder,
  opensTerminal,
  parentFolder,
  targetLabel, compareSessions, orderAfterDrop, sortedByHand } from "./sessionList";

const COLLAPSED_KEY = "termalith.collapsedFolders";
const FAVORITES = "\u0000favorites";

/** Closed folders are remembered per device (a convenience, not data). */
function loadCollapsed(): Set<string> {
  try {
    const v = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]");
    return new Set(Array.isArray(v) ? v.filter((x) => typeof x === "string") : []);
  } catch {
    return new Set();
  }
}

function saveCollapsed(paths: Set<string>) {
  try {
    localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...paths]));
  } catch {
    // Storage unavailable: folders just reopen next time.
  }
}

interface Props {
  sessions: SessionRecord[];
  /** Folders stored on their own (may be empty). */
  folders: string[];
  /** Folder icons by path (case-insensitive paths, lower-cased keys). */
  folderIcons: Map<string, SessionIcon>;
  onSetFolderIcon: (path: string, icon: SessionIcon | null) => void;
  onConnect: (s: SessionRecord) => void;
  /** Opens several sessions at once (asks first when they are many). */
  onOpenAll: (sessions: SessionRecord[]) => void;
  /** Opens the sessions and offers to broadcast typing to all of them. */
  onOpenAndBroadcast: (sessions: SessionRecord[]) => void;
  /** SSH sessions: a file browser tab without a shell. */
  onOpenFiles: (s: SessionRecord) => void;
  /** SSH sessions: connect with another user name. */
  onConnectAs: (s: SessionRecord) => void;
  onEdit: (s: SessionRecord) => void;
  onDelete: (s: SessionRecord) => void;
  onForgetSecret: (s: SessionRecord) => void;
  /** New session, optionally inside a folder. */
  onNew: (folder?: string) => void;
  /** Folder changes reject with an error message to keep the editor open. */
  onCreateFolder: (path: string) => Promise<void>;
  onRenameFolder: (from: string, to: string) => Promise<void>;
  onDeleteFolder: (path: string) => void;
  onMoveSession: (s: SessionRecord, folder: string | null) => void;
  onImport: () => void;
  onToggleFavorite: (s: SessionRecord) => void;
  onDuplicate: (s: SessionRecord) => void;
  /** Several selected sessions (Cmd/Ctrl+click, Shift+click). */
  onBulkEdit: (sessions: SessionRecord[]) => void;
  onBulkDelete: (sessions: SessionRecord[]) => void;
  /** Exports one folder with its subfolders. */
  onExportFolder: (path: string) => void;
  /** Sorts by hand: these session ids, in this order, in `folder`; [] sorts by name. */
  onReorder: (folder: string | null, ids: string[]) => void;
  /** Link lights of sessions with open tabs. */
  links?: Map<string, LinkState>;
}

/** Everything but the data: what the list asks the window to do. */
export type SidebarHandlers = Omit<Props, "sessions" | "folders" | "folderIcons" | "links">;

type MenuItem = { label: string; run: () => void; danger?: boolean; disabled?: string } | "sep";
interface MenuState {
  x: number;
  y: number;
  items: MenuItem[];
}
type Editing = { kind: "new"; parent: string } | { kind: "rename"; path: string };
type DragItem = { kind: "session"; session: SessionRecord } | { kind: "folder"; path: string };
interface DragState {
  item: DragItem;
  label: string;
  x: number;
  y: number;
  /** Folder path under the pointer ("" = top level), or null for no valid target. */
  target: string | null;
  /** A session row under the pointer: drop before or after it (manual order). */
  row?: { id: string; after: boolean } | null;
}

/** Closes a floating menu on outside click or Escape. */
function useDismiss(open: boolean, ref: React.RefObject<HTMLElement | null>, close: () => void) {
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) close();
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && close();
    window.addEventListener("mousedown", down);
    window.addEventListener("keydown", esc);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", esc);
      window.removeEventListener("blur", close);
    };
  }, [open, ref, close]);
}

/** Inline name field for a new or renamed folder. */
function FolderNameInput({
  initial,
  onSubmit,
  onCancel,
}: {
  initial: string;
  onSubmit: (name: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [value, setValue] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const busy = useRef(false);
  const submit = async () => {
    if (busy.current) return;
    if (!value.trim()) return onCancel();
    busy.current = true;
    try {
      await onSubmit(value);
    } catch (e) {
      setError(String((e as { message?: string })?.message ?? e));
      busy.current = false;
    }
  };
  return (
    <div className="folder-edit">
      <Icon name="folder" className="folder-icon" />
      <input
        // biome-ignore lint/a11y/noAutofocus: the field appears because the user asked to name a folder
        autoFocus
        value={value}
        aria-label="Folder name"
        aria-invalid={error ? true : undefined}
        title={error ?? "Enter to save, Esc to cancel. Use / for subfolders."}
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => {
          setValue(e.target.value);
          setError(null);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") void submit();
          if (e.key === "Escape") onCancel();
        }}
        onBlur={() => (error ? onCancel() : void submit())}
      />
      {error && (
        <span className="folder-edit-error" role="alert">
          {error}
        </span>
      )}
    </div>
  );
}

/** Puts the label of what is dragged next to the pointer. */
function placeGhost(el: HTMLElement, at: { x: number; y: number }) {
  el.style.left = `${at.x + 12}px`;
  el.style.top = `${at.y + 8}px`;
}

/** Session rows added per chunk in long lists. */
const ROW_CHUNK = 300;

/** What a session row asks the list to do; the same object on every render. */
interface RowHandlers {
  /** A click: selects (with Cmd/Ctrl/Shift) or connects. */
  click: (e: React.MouseEvent, s: SessionRecord) => void;
  keyDown: (e: React.KeyboardEvent<HTMLElement>, s: SessionRecord) => void;
  menu: (e: React.MouseEvent, s: SessionRecord) => void;
  dragStart: (e: React.PointerEvent, s: SessionRecord) => void;
  showTag: (tag: string) => void;
  toggleFavorite: (s: SessionRecord) => void;
  openFiles: (s: SessionRecord) => void;
  edit: (s: SessionRecord) => void;
  /** The pointer or focus came to a row; the previous one is told to hide its buttons. */
  activate: (setActive: (on: boolean) => void) => void;
}

/**
 * One session. Memoized with plain values, so a change to one row (or to a
 * tab) does not render thousands of others.
 */
const SessionRow = memo(function SessionRow({
  s,
  inFavorites,
  jump,
  link,
  selected,
  selecting,
  dragging,
  drop,
  on,
}: {
  s: SessionRecord;
  inFavorites: boolean;
  /** Name of the jump host, if the session uses one. */
  jump: string | null;
  link: LinkState | undefined;
  selected: boolean;
  /** Some sessions are selected (rows then say whether they are). */
  selecting: boolean;
  dragging: boolean;
  drop: "before" | "after" | null;
  on: RowHandlers;
}) {
  /** Only the row under the pointer or with focus draws its action buttons. */
  const [active, setActive] = useState(false);
  const protocol = s.filesOnly ? "sftp" : s.mosh ? "mosh" : (s.protocol ?? "ssh");
  const auth = authLabel(s);
  const extras = [auth !== protocol.toUpperCase() ? auth : "", jump ? `via ${jump}` : "", s.forwardAgent ? "agent fwd" : "", s.x11Forward ? "X11" : ""].filter(Boolean);
  return (
    <li
      data-row={inFavorites || s.shared ? undefined : s.id}
      className={`session-item ${dragging ? "dragging" : ""} ${selected ? "selected" : ""} ${drop ? `drop-${drop}` : ""}`}
      onContextMenu={(e) => on.menu(e, s)}
      onPointerEnter={() => on.activate(setActive)}
      onFocus={() => on.activate(setActive)}
    >
      <button
        type="button"
        className="session"
        data-nav="session"
        data-session-id={inFavorites ? undefined : s.id}
        aria-pressed={selecting ? selected : undefined}
        onClick={(e) => on.click(e, s)}
        onKeyDown={(e) => on.keyDown(e, s)}
        onPointerDown={inFavorites ? undefined : (e) => on.dragStart(e, s)}
        title={`Connect to ${targetLabel(s)}`}
        aria-label={`${s.name}, ${protocol.toUpperCase()} ${targetLabel(s)}${extras.length ? `, ${extras.join(", ")}` : ""}`}
      >
        {s.icon ? (
          <span className="session-icon-box" title={protocol.toUpperCase()}>
            <SessionIconGlyph icon={s.icon} size={18} />
          </span>
        ) : (
          <ProtocolBadge protocol={protocol} />
        )}
        <span className="session-text">
          <span className="session-name">
            {s.name}
            {s.favorite && !inFavorites && <Icon name="star" size={11} className="session-star" />}
            {s.shared && <span className="session-shared" title="From a shared session file (read-only)">shared</span>}
          </span>
          <span className="session-target">
            {targetLabel(s)}
            {extras.length > 0 && <span className="session-extra">{extras.join(", ")}</span>}
          </span>
        </span>
        {link && <LinkLight state={link} />}
      </button>
      {(s.tags?.length ?? 0) > 0 && (
        <span className="session-tags">
          {s.tags?.map((t) => (
            <button key={t} type="button" className="tag" title={`Show sessions tagged ${t}`} onClick={() => on.showTag(t)}>
              #{t}
            </button>
          ))}
        </span>
      )}
      {active && (
      <span className="row-actions">
        <button
          type="button"
          className={`icon ${s.favorite ? "starred" : ""}`}
          onClick={() => on.toggleFavorite(s)}
          aria-label={s.favorite ? `Remove ${s.name} from favorites` : `Add ${s.name} to favorites`}
          title={s.favorite ? "Remove from favorites" : "Add to favorites"}
        >
          <Icon name="star" size={14} />
        </button>
        {protocol === "ssh" && (
          <button type="button" className="icon" onClick={() => on.openFiles(s)} aria-label={`Browse files on ${s.name}`} title="Browse files (SFTP)">
            <Icon name="files" size={14} />
          </button>
        )}
        {!s.shared && (
          <button type="button" className="icon" onClick={() => on.edit(s)} aria-label={`Edit ${s.name}`} title="Edit">
            <Icon name="edit" size={14} />
          </button>
        )}
        <button
          type="button"
          className="icon"
          aria-label={`More actions for ${s.name}`}
          title="More"
          onClick={(e) => on.menu(e, s)}
        >
          <Icon name="more" size={14} />
        </button>
      </span>
      )}
    </li>
  );
});

export const Sidebar = memo(function Sidebar(p: Props) {
  const [query, setQuery] = useState("");
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [drag, setDrag] = useState<DragState | null>(null);
  const [moving, setMoving] = useState<DragItem | null>(null);
  const [iconFor, setIconFor] = useState<string | null>(null);
  /** Session ids picked with Cmd/Ctrl+click or Shift+click. */
  const [selected, setSelected] = useState<Set<string>>(new Set());
  /** Where a Shift+click range starts. */
  const anchor = useRef<string | null>(null);
  const listRef = useRef<HTMLElement>(null);
  const selectedSessions = useMemo(() => p.sessions.filter((s) => selected.has(s.id)), [p.sessions, selected]);
  // Deleted or filtered-away sessions leave the selection.
  useEffect(() => {
    setSelected((sel) => {
      const ids = new Set(p.sessions.map((s) => s.id));
      const kept = [...sel].filter((id) => ids.has(id));
      return kept.length === sel.size ? sel : new Set(kept);
    });
  }, [p.sessions]);
  /** Cmd/Ctrl+click toggles a row, Shift+click selects the range from the last one. */
  const pick = (e: React.MouseEvent, s: SessionRecord): boolean => {
    if (e.shiftKey && anchor.current) {
      const ids = [...(listRef.current?.querySelectorAll<HTMLElement>("[data-session-id]") ?? [])].map(
        (el) => el.dataset.sessionId as string,
      );
      const a = ids.indexOf(anchor.current);
      const b = ids.indexOf(s.id);
      if (a >= 0 && b >= 0) {
        const [from, to] = a < b ? [a, b] : [b, a];
        setSelected(new Set(ids.slice(from, to + 1)));
        return true;
      }
    }
    if (e.metaKey || e.ctrlKey || e.shiftKey) {
      setSelected((sel) => {
        const next = new Set(sel);
        if (next.has(s.id)) next.delete(s.id);
        else next.add(s.id);
        return next;
      });
      anchor.current = s.id;
      return true;
    }
    anchor.current = s.id;
    if (selected.size > 0) setSelected(new Set());
    return false;
  };
  const menuRef = useRef<HTMLDivElement>(null);
  /** Set after a drag so the click that ends it does not also connect. */
  const suppressClick = useRef(false);
  useDismiss(menu !== null, menuRef, () => setMenu(null));
  const folderPaths = useMemo(() => allFolderPaths(p.sessions, p.folders), [p.sessions, p.folders]);

  // The box updates at once; a long list catches up in the background.
  const deferredQuery = useDeferredValue(query);
  const searching = deferredQuery.trim() !== "";
  const filtered = useMemo(() => filterSessions(p.sessions, deferredQuery), [p.sessions, deferredQuery]);
  const favorites = useMemo(() => filtered.filter((s) => s.favorite), [filtered]);
  /** Session names by id, for "via <jump host>" without a search per row. */
  const nameById = useMemo(() => new Map(p.sessions.map((s) => [s.id, s.name])), [p.sessions]);
  /** Hides the action buttons of the row that showed them last. */
  const activeRow = useRef<((on: boolean) => void) | null>(null);
  // Long lists render in chunks, so typing and scrolling stay responsive
  // while the rest of thousands of rows is added.
  // The limit belongs to one list: a new search starts again at one chunk
  // in the same render, and each later chunk waits for a painted frame.
  const [chunks, setChunks] = useState<{ list: SessionRecord[]; limit: number }>({ list: filtered, limit: ROW_CHUNK });
  const rowLimit = chunks.list === filtered ? chunks.limit : ROW_CHUNK;
  const totalRows = filtered.length + favorites.length;
  useEffect(() => {
    if (rowLimit >= totalRows) return;
    const frame = requestAnimationFrame(() => setChunks({ list: filtered, limit: rowLimit + ROW_CHUNK }));
    return () => cancelAnimationFrame(frame);
  }, [rowLimit, totalRows, filtered]);
  /** Rows drawn so far in this render (reset below, before the tree). */
  const drawn = { n: 0 };
  // Empty folders only make sense when not searching.
  const tree = useMemo(() => buildTree(filtered, searching ? [] : p.folders), [filtered, searching, p.folders]);
  const [collapsed, setCollapsed] = useState<Set<string>>(loadCollapsed);
  const setOpen = (path: string, open: boolean) =>
    setCollapsed((c) => {
      if (c.has(path) !== open) return c;
      const next = new Set(c);
      if (open) next.delete(path);
      else next.add(path);
      saveCollapsed(next);
      return next;
    });
  const isOpen = (path: string) => searching || !collapsed.has(path);

  const startNewFolder = (parent: string) => {
    if (parent) setOpen(parent, true);
    setEditing({ kind: "new", parent });
  };

  /** Where focus returns when a context menu closes. */
  const menuOpener = useRef<HTMLElement | null>(null);
  const openMenuAt = (x: number, y: number, items: MenuItem[]) => {
    menuOpener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setMenu({
      x: Math.min(x, window.innerWidth - 200),
      y: Math.max(8, Math.min(y, window.innerHeight - 30 * items.length - 16)),
      items,
    });
  };
  const openMenu = (e: React.MouseEvent, items: MenuItem[]) => {
    e.preventDefault();
    e.stopPropagation();
    const { x, y } = menuPoint(e);
    openMenuAt(x, y, items);
  };
  /** Shift+F10 or the context-menu key opens the row's menu below it. */
  const menuKey = (e: React.KeyboardEvent<HTMLElement>, items: () => MenuItem[]) => {
    if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      e.preventDefault();
      e.stopPropagation();
      const r = e.currentTarget.getBoundingClientRect();
      openMenuAt(r.left + 16, r.bottom, items());
    }
  };
  const closeMenu = () => {
    setMenu(null);
    menuOpener.current?.focus();
  };
  // Focus the first item when a menu opens, so it works from the keyboard.
  useEffect(() => {
    if (menu) focusFirstItem(menuRef.current);
  }, [menu]);

  const bulkMenu = (list: SessionRecord[]): MenuItem[] => {
    const own = list.filter((x) => !x.shared);
    return [
      { label: `Connect all (${list.length})`, run: () => p.onOpenAll(list) },
      ...(list.filter(opensTerminal).length > 1
        ? [
            {
              label: `Open all and type into them at once (${list.filter(opensTerminal).length})…`,
              run: () => p.onOpenAndBroadcast(list.filter(opensTerminal)),
            },
          ]
        : []),
      "sep",
      ...(own.length > 0
        ? [
            { label: `Edit ${own.length} sessions…`, run: () => p.onBulkEdit(own) },
            "sep" as const,
            { label: `Delete ${own.length} sessions…`, run: () => p.onBulkDelete(own), danger: true },
          ]
        : []),
      { label: "Clear selection", run: () => setSelected(new Set()) },
    ];
  };
  const rowMenu = (s: SessionRecord): MenuItem[] =>
    selected.has(s.id) && selected.size > 1 ? bulkMenu(selectedSessions) : sessionMenu(s);

  /** Back to sorting by name for sessions outside folders, which have no folder menu. */
  const sortTopLevel = (): MenuItem[] =>
    sortedByHand(p.sessions, "") ? [{ label: "Sort top level by name", run: () => p.onReorder(null, []) }] : [];

  const sessionMenu = (s: SessionRecord): MenuItem[] => [
    { label: "Connect", run: () => p.onConnect(s) },
    ...((s.protocol ?? "ssh") === "ssh" && !s.mosh ? [{ label: "Connect as…", run: () => p.onConnectAs(s) }] : []),
    ...((s.protocol ?? "ssh") === "ssh" && !s.filesOnly ? [{ label: "Browse files (SFTP)", run: () => p.onOpenFiles(s) }] : []),
    "sep",
    ...(s.shared ? [] : [{ label: "Edit…", run: () => p.onEdit(s) }]),
    { label: s.shared ? "Duplicate as my session" : "Duplicate", run: () => p.onDuplicate(s) },
    { label: s.favorite ? "Remove from favorites" : "Add to favorites", run: () => p.onToggleFavorite(s) },
    ...(s.shared ? [] : [{ label: "Move to folder…", run: () => setMoving({ kind: "session", session: s }) }]),
    ...(normalizeFolder(s.folder) === "" ? sortTopLevel() : []),
    ...(s.hasSavedSecret ? [{ label: "Forget saved password", run: () => p.onForgetSecret(s) }] : []),
    ...(s.shared ? [] : ["sep" as const, { label: "Delete…", run: () => p.onDelete(s), danger: true }]),
  ];

  const folderMenu = (node: FolderNode): MenuItem[] => {
    const inside = allSessions(node);
    return [
      { label: "New session here…", run: () => p.onNew(node.path) },
      { label: "New subfolder", run: () => startNewFolder(node.path) },
      ...(inside.length > 0
        ? [{ label: `Open all (${inside.length})`, run: () => p.onOpenAll(inside) }]
        : []),
      ...(inside.filter(opensTerminal).length > 1
        ? [
            {
              label: `Open all and type into them at once (${inside.filter(opensTerminal).length})…`,
              run: () => p.onOpenAndBroadcast(inside.filter(opensTerminal)),
            },
          ]
        : []),
      "sep",
      ...(inside.length > 0 ? [{ label: `Export folder (${inside.length})…`, run: () => p.onExportFolder(node.path) }] : []),
      ...(sortedByHand(p.sessions, node.path)
        ? [{ label: "Sort by name", run: () => p.onReorder(node.path, []) }]
        : []),
      { label: "Icon…", run: () => setIconFor(node.path) },
      { label: "Rename", run: () => setEditing({ kind: "rename", path: node.path }) },
      { label: "Move to folder…", run: () => setMoving({ kind: "folder", path: node.path }) },
      {
        label: "Delete folder",
        run: () => p.onDeleteFolder(node.path),
        danger: true,
        disabled: inside.length > 0 ? "Move or delete the sessions in it first" : undefined,
      },
    ];
  };

  const moveFolder = (from: string, target: string) => {
    const to = folderDropPath(from, target);
    if (to) void p.onRenameFolder(from, to).catch(() => {});
  };

  // ---- drag and drop (pointer-based: HTML5 DnD conflicts with the window's file drop)
  const pending = useRef<{ item: DragItem; label: string; x: number; y: number } | null>(null);
  /** The session row under the pointer, for dropping a session before or after it. */
  const rowAt = (x: number, y: number, item: DragItem): { id: string; after: boolean } | null => {
    if (item.kind !== "session" || item.session.shared) return null;
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-row]");
    const id = el?.dataset.row;
    if (!el || !id || id === item.session.id) return null;
    const r = el.getBoundingClientRect();
    return { id, after: y > r.top + r.height / 2 };
  };
  const dropTarget = (x: number, y: number, item: DragItem): string | null => {
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-drop]");
    if (!el) return null;
    const target = el.dataset.drop ?? "";
    if (item.kind === "folder") return folderDropPath(item.path, target) ? target : null;
    return normalizeFolder(item.session.folder).toLowerCase() === target.toLowerCase() ? null : target;
  };
  /** Mirrors `drag` so pointer handlers never see a stale value. */
  const dragRef = useRef<DragState | null>(null);
  const ghostRef = useRef<HTMLDivElement>(null);
  const updateDrag = (d: DragState | null) => {
    const before = dragRef.current;
    dragRef.current = d;
    if (before && d && before.target === d.target && before.row?.id === d.row?.id && before.row?.after === d.row?.after) {
      // Same place to drop: only the label next to the pointer moves.
      if (ghostRef.current) placeGhost(ghostRef.current, d);
      return;
    }
    setDrag(d);
  };
  useEffect(() => {
    const move = (e: PointerEvent) => {
      const start = pending.current;
      if (!start) return;
      if (!dragRef.current && Math.hypot(e.clientX - start.x, e.clientY - start.y) < 6) return;
      const row = rowAt(e.clientX, e.clientY, start.item);
      updateDrag({ ...start, x: e.clientX, y: e.clientY, row, target: row ? null : dropTarget(e.clientX, e.clientY, start.item) });
    };
    const up = (e: PointerEvent) => {
      pending.current = null;
      const current = dragRef.current;
      if (!current) return;
      suppressClick.current = true;
      setTimeout(() => {
        suppressClick.current = false;
      }, 0);
      const row = rowAt(e.clientX, e.clientY, current.item);
      const target = dropTarget(e.clientX, e.clientY, current.item);
      updateDrag(null);
      if (row && current.item.kind === "session") {
        const over = p.sessions.find((x) => x.id === row.id);
        if (over && !over.shared) {
          const folder = normalizeFolder(over.folder);
          const siblings = p.sessions
            .filter((x) => normalizeFolder(x.folder).toLowerCase() === folder.toLowerCase())
            .sort(compareSessions)
            .map((x) => x.id);
          p.onReorder(folder || null, orderAfterDrop(siblings, current.item.session.id, row.id, row.after));
          return;
        }
      }
      if (target === null) return;
      if (current.item.kind === "session") p.onMoveSession(current.item.session, target || null);
      else moveFolder(current.item.path, target);
    };
    const cancel = (e: KeyboardEvent) => {
      if (e.key === "Escape" && pending.current) {
        pending.current = null;
        updateDrag(null);
      }
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("keydown", cancel);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("keydown", cancel);
    };
  });
  const dragStart = (e: React.PointerEvent, item: DragItem, label: string) => {
    if (e.button !== 0 || searching) return;
    pending.current = { item, label, x: e.clientX, y: e.clientY };
  };
  const rowHandlers = useHandlers<RowHandlers>({
    click: (e, s) => {
      if (suppressClick.current || pick(e, s)) return;
      p.onConnect(s);
    },
    keyDown: (e, s) => {
      if (e.key === "Escape" && selected.size > 0) {
        e.stopPropagation();
        setSelected(new Set());
        return;
      }
      menuKey(e, () => rowMenu(s));
    },
    menu: (e, s) => openMenu(e, rowMenu(s)),
    dragStart: (e, s) => dragStart(e, { kind: "session", session: s }, s.name),
    showTag: (tag) => setQuery(`#${tag}`),
    toggleFavorite: (s) => p.onToggleFavorite(s),
    openFiles: (s) => p.onOpenFiles(s),
    edit: (s) => p.onEdit(s),
    activate: (setActive) => {
      if (activeRow.current === setActive) return;
      activeRow.current?.(false);
      activeRow.current = setActive;
      setActive(true);
    },
  });
  const guardClick = (run: () => void) => () => {
    if (!suppressClick.current) run();
  };

  const sessionRow = (s: SessionRecord, inFavorites = false) => {
    if (drawn.n >= rowLimit) return null;
    drawn.n++;
    return (
      <SessionRow
        key={`${inFavorites ? "fav-" : ""}${s.id}`}
        s={s}
        inFavorites={inFavorites}
        jump={s.jumpVia ? (nameById.get(s.jumpVia) ?? "?") : null}
        link={p.links?.get(s.id)}
        selected={selected.has(s.id)}
        selecting={selected.size > 0}
        dragging={drag?.item.kind === "session" && drag.item.session.id === s.id}
        drop={!inFavorites && drag?.row?.id === s.id ? (drag.row.after ? "after" : "before") : null}
        on={rowHandlers}
      />
    );
  };

  /** Arrow keys move between rows; Right/Left open and close folders. */
  const treeKey = (e: React.KeyboardEvent<HTMLElement>) => {
    const row = e.target as HTMLElement;
    if (!row.dataset.nav) return;
    const rows = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-nav]")];
    const i = rows.indexOf(row);
    const go = (el: HTMLElement | null | undefined) => {
      e.preventDefault();
      el?.focus();
    };
    const path = row.dataset.path;
    const isFolder = row.dataset.nav === "folder" && path !== undefined;
    const open = row.getAttribute("aria-expanded") === "true";
    // The folder this row is in: for a folder row, skip its own <li>.
    const parentToggle = () =>
      (isFolder ? row.closest("li.folder")?.parentElement : row)
        ?.closest("li.folder")
        ?.querySelector<HTMLElement>(":scope > .folder-head [data-nav]");
    switch (e.key) {
      case "ArrowDown":
        return go(rows[i + 1]);
      case "ArrowUp":
        return go(rows[i - 1]);
      case "Home":
        return go(rows[0]);
      case "End":
        return go(rows.at(-1));
      case "ArrowRight":
        if (!isFolder) return;
        if (!open) {
          e.preventDefault();
          setOpen(path, true);
        } else go(rows[i + 1]);
        return;
      case "ArrowLeft":
        if (isFolder && open) {
          e.preventDefault();
          setOpen(path, false);
        } else go(parentToggle());
        return;
    }
  };

  const newFolderRow = (parent: string) =>
    editing?.kind === "new" && editing.parent === parent ? (
      <li key="\u0000new" className="folder">
        <FolderNameInput
          initial="New folder"
          onCancel={() => setEditing(null)}
          onSubmit={async (name) => {
            await p.onCreateFolder(joinFolder(parent, name));
            setEditing(null);
          }}
        />
      </li>
    ) : null;

  /** A folder header that opens and closes, then its subfolders and sessions. */
  const folder = (node: FolderNode, favorites = false): ReactElement => {
    const open = isOpen(node.path);
    const renaming = editing?.kind === "rename" && editing.path === node.path;
    const isTarget = drag?.target === node.path;
    return (
      <li key={node.path} className={`folder ${isTarget ? "drop-target" : ""}`}>
        {renaming ? (
          <FolderNameInput
            initial={node.name}
            onCancel={() => setEditing(null)}
            onSubmit={async (name) => {
              const to = joinFolder(parentFolder(node.path), name);
              if (to !== node.path) await p.onRenameFolder(node.path, to);
              setEditing(null);
            }}
          />
        ) : (
          <div
            className="folder-head"
            data-drop={favorites ? undefined : node.path}
            onContextMenu={favorites ? undefined : (e) => openMenu(e, folderMenu(node))}
          >
            <button
              type="button"
              className="folder-toggle"
              aria-expanded={open}
              aria-label={`${node.name} folder, ${node.total} session${node.total === 1 ? "" : "s"}`}
              data-nav="folder"
              data-path={node.path}
              onClick={guardClick(() => setOpen(node.path, !open))}
              onKeyDown={favorites ? undefined : (e) => menuKey(e, () => folderMenu(node))}
              onPointerDown={favorites ? undefined : (e) => dragStart(e, { kind: "folder", path: node.path }, node.name)}
              title={open ? "Collapse" : "Expand"}
            >
              <Icon name="chevron" size={12} className={`caret ${open ? "open" : ""}`} />
              {favorites ? (
                <Icon name="star" className="folder-icon fav" />
              ) : p.folderIcons.get(node.path.toLowerCase()) ? (
                <SessionIconGlyph icon={p.folderIcons.get(node.path.toLowerCase())!} className="folder-icon" />
              ) : (
                <Icon name={open ? "folderOpen" : "folder"} className="folder-icon" />
              )}
              <span className="folder-name">{node.name}</span>
              {node.total > 0 && <span className="folder-count">{node.total}</span>}
            </button>
            {!favorites && (
              <button
                type="button"
                className="icon folder-more"
                aria-label={`Actions for folder ${node.name}`}
                title="Folder actions"
                onClick={(e) => openMenu(e, folderMenu(node))}
              >
                <Icon name="more" size={14} />
              </button>
            )}
          </div>
        )}
        {open && (
          <ul className="folder-children">
            {newFolderRow(node.path)}
            {node.folders.map((f) => folder(f))}
            {node.sessions.map((s) => sessionRow(s, favorites))}
            {!favorites && node.folders.length === 0 && node.sessions.length === 0 && editing?.kind !== "new" && (
              <li className="folder-empty">
                Empty. Drag sessions here or{" "}
                <button type="button" className="link" onClick={() => p.onNew(node.path)}>
                  add one
                </button>
                .
              </li>
            )}
          </ul>
        )}
      </li>
    );
  };

  return (
    <aside className="sidebar" aria-label="Sessions">
      <div className="sidebar-head">
        <h2>Sessions</h2>
        <span className="sidebar-head-actions">
          <button type="button" className="icon" onClick={() => startNewFolder("")} aria-label="New folder" title="New folder">
            <Icon name="folderPlus" />
          </button>
          <button type="button" className="icon" onClick={() => p.onNew()} aria-label="New session" title="New session">
            <Icon name="plus" />
          </button>
        </span>
      </div>
      <label className="search">
        <Icon name="search" size={14} />
        <input
          type="search"
          placeholder="Search, or #tag"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          aria-label="Search sessions"
        />
      </label>
      {selected.size > 1 && (
        <div className="selection-bar" role="toolbar" aria-label="Selected sessions">
          <span>{selected.size} selected</span>
          <button type="button" className="link" onClick={() => p.onBulkEdit(selectedSessions.filter((x) => !x.shared))}>
            Edit…
          </button>
          <button type="button" className="link" onClick={(e) => openMenu(e, bulkMenu(selectedSessions))}>
            More
          </button>
          <button type="button" className="icon" aria-label="Clear selection" title="Clear selection (Esc)" onClick={() => setSelected(new Set())}>
            <Icon name="x" size={12} />
          </button>
        </div>
      )}
      <nav
        ref={listRef}
        className={`session-list ${drag?.target === "" ? "drop-target" : ""} ${drag ? "is-dragging" : ""}`}
        aria-label="Saved sessions (arrow keys move, Shift+F10 opens actions)"
        onKeyDown={treeKey}
        data-drop=""
        onContextMenu={(e) =>
          openMenu(e, [
            { label: "New session…", run: () => p.onNew() },
            { label: "New folder", run: () => startNewFolder("") },
            ...sortTopLevel(),
          ])
        }
      >
        {p.sessions.length === 0 && p.folders.length === 0 && !editing && (
          <div className="empty">
            <p>No saved sessions yet.</p>
            <button type="button" className="primary" onClick={() => p.onNew()}>
              New session
            </button>
            <button type="button" className="link" onClick={p.onImport}>
              Import from ~/.ssh/config
            </button>
          </div>
        )}
        {p.sessions.length > 0 && searching && filtered.length === 0 && <p className="empty">No matches.</p>}
        <ul className="tree">
          {newFolderRow("")}
          {favorites.length > 0 &&
            folder({ name: "Favorites", path: FAVORITES, folders: [], sessions: favorites, total: favorites.length }, true)}
          {tree.folders.map((f) => folder(f))}
          {tree.sessions.map((s) => sessionRow(s))}
        </ul>
      </nav>
      {menu && (
        <div
          ref={menuRef}
          className="menu context-menu"
          role="menu"
          style={{ left: menu.x, top: menu.y }}
          onKeyDown={(e) => menuKeyDown(e, closeMenu)}
        >
          {menu.items.map((item, i) =>
            item === "sep" ? (
              // biome-ignore lint/suspicious/noArrayIndexKey: separators have no identity
              <hr key={`sep-${i}`} />
            ) : (
              <button
                key={item.label}
                type="button"
                role="menuitem"
                className={item.danger ? "danger" : undefined}
                disabled={item.disabled !== undefined}
                title={item.disabled}
                onClick={() => {
                  closeMenu();
                  item.run();
                }}
              >
                {item.label}
              </button>
            ),
          )}
        </div>
      )}
      {moving && (
        <MoveDialog
          what={moving.kind === "session" ? `"${moving.session.name}"` : `folder "${folderPath(moving.path).at(-1)}"`}
          targets={moveTargets(
            folderPaths,
            moving.kind === "session" ? { kind: "session", folder: moving.session.folder } : moving,
          )}
          onCancel={() => setMoving(null)}
          onMove={(target) => {
            if (moving.kind === "session") p.onMoveSession(moving.session, target || null);
            else moveFolder(moving.path, target);
            setMoving(null);
          }}
        />
      )}
      {iconFor !== null && (
        <FolderIconDialog
          name={folderPath(iconFor).at(-1) ?? iconFor}
          initial={p.folderIcons.get(iconFor.toLowerCase()) ?? null}
          onCancel={() => setIconFor(null)}
          onSave={(icon) => {
            p.onSetFolderIcon(iconFor, icon);
            setIconFor(null);
          }}
        />
      )}
      {drag && (
        <div ref={ghostRef} className="drag-ghost" style={{ left: drag.x + 12, top: drag.y + 8 }} aria-hidden="true">
          {drag.item.kind === "folder" ? <Icon name="folder" size={13} /> : <ProtocolBadge protocol={drag.item.session.filesOnly ? "sftp" : (drag.item.session.protocol ?? "ssh")} />}
          {drag.label}
          <span className="drag-hint">
            {drag.target === null ? "" : drag.target ? `→ ${folderPath(drag.target).at(-1)}` : "→ top level"}
          </span>
        </div>
      )}
    </aside>
  );
});

function FolderIconDialog({
  name,
  initial,
  onCancel,
  onSave,
}: {
  name: string;
  initial: SessionIcon | null;
  onCancel: () => void;
  onSave: (icon: SessionIcon | null) => void;
}) {
  const [icon, setIcon] = useState<SessionIcon | null>(initial);
  return (
    <Dialog
      title={`Icon for "${name}"`}
      onCancel={onCancel}
      actions={
        <>
          <button type="button" onClick={onCancel}>
            Cancel
          </button>
          <button type="button" className="primary" onClick={() => onSave(icon)}>
            Save
          </button>
        </>
      }
    >
      <IconPicker value={icon} onChange={setIcon} automaticLabel="Folder" />
    </Dialog>
  );
}
