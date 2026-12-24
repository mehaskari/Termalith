import { useEffect, useRef, useState } from "react";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { SearchAddon } from "@xterm/addon-search";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import {
  DEFAULT_SETTINGS,
  type ExitPayload,
  type Settings,
  isIpcError,
  moveTerminalToWindow,
  openWebLink,
  saveTerminalOutput,
} from "./api";
import { OutputHighlighter } from "./highlight";
import { publishOutput } from "./outputTap";
import { parseOsc7 } from "./osc7";
import { type ResolvedTheme, fontStack, terminalTheme } from "../ui/theme";
import {
  type Opener,
  type TerminalId,
  ackTerminal,
  closeTerminal,
  resizeTerminal,
  writeTerminal,
} from "./api";
import { AckBatcher, InputQueue } from "./flow";
import { type GpuUser, gpuPool } from "./gpuPool";
import { type WebLink, followLink, webLink } from "./links";
import { connectFailureLines, describeError, describeExit } from "./messages";
import { pasteWarnings, revealHidden } from "./pasteCheck";
import { onTerminalData } from "./typedInput";
import { Dialog } from "../ui/Dialog";
import { focusFirstItem, menuKeyDown } from "../ui/menuKeys";
import { isMacPlatform } from "../ui/shortcuts";

type TerminalAction = "find" | "copy" | "paste" | "save" | "move" | "selectAll" | "clear" | "copyAll";

/** Keys shown next to the right-click menu items. */
const MENU_KEYS: Partial<Record<TerminalAction, string>> = isMacPlatform()
  ? { copy: "⌘C", paste: "⌘V", find: "⌘F" }
  : { copy: "Ctrl+Shift+C", paste: "Ctrl+Shift+V", find: "Ctrl+Shift+F" };


interface Props {
  /** Creates the backend terminal; called once per mount. */
  open: Opener;
  /** Visible tab: refit and focus when it becomes active. */
  active: boolean;
  /** Takes the keyboard when it opens in the visible tab (default). */
  focusOnOpen?: boolean;
  onReady?: (id: TerminalId) => void;
  onFailed?: (error: unknown) => void;
  /** The session ended; `payload.exit` is null when no exit status came
   * (for SSH: the connection was lost rather than the shell exiting). */
  onExited?: (payload: ExitPayload) => void;
  /** What the user typed or pasted into this terminal, without xterm's own replies (for broadcast and macros). */
  onInput?: (data: string) => void;
  settings?: Settings;
  theme?: ResolvedTheme;
  /** One-shot command from a keyboard shortcut; `seq` changes per request. */
  command?: { seq: number; action: "find" | "copy" | "paste" | "save" | "move" };
  /** Label for saved output files (the tab title). */
  label?: string;
  /** A short message for the user (e.g. where output was saved). */
  onNotice?: (message: string) => void;
  /** The shell reported its folder (OSC 7). */
  onFolder?: (host: string, path: string) => void;
  /** Output arrived while this terminal was not shown (once until shown again). */
  onActivity?: () => void;
  /** The terminal now lives in its own window ("move" command); unmounting must not close it. */
  onMoved?: () => void;
}

/**
 * The terminal's scrollback and screen as plain text, trailing blank lines
 * dropped. A long line that only wrapped at the terminal's width stays one.
 */
export function bufferLines(term: Pick<Terminal, "buffer">): string[] {
  const buf = term.buffer.active;
  const lines: string[] = [];
  for (let i = 0; i < buf.length; i++) {
    const line = buf.getLine(i);
    // Spaces at the end of a row belong to the line when it goes on below.
    const text = line?.translateToString(!buf.getLine(i + 1)?.isWrapped) ?? "";
    if (line?.isWrapped && lines.length) lines[lines.length - 1] += text;
    else lines.push(text);
  }
  while (lines.length && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/** Draws `term` with WebGL while the pool allows it, else with xterm's DOM renderer. */
function gpuUser(term: Terminal): GpuUser {
  let webgl: WebglAddon | null = null;
  let canvases: HTMLCanvasElement[] = [];
  const user: GpuUser = {
    attach: () => {
      const addon = new WebglAddon();
      const before = new Set(term.element?.querySelectorAll("canvas"));
      try {
        addon.onContextLoss(() => gpuPool.remove(user));
        term.loadAddon(addon);
      } catch {
        addon.dispose();
        return false;
      }
      webgl = addon;
      canvases = [...(term.element?.querySelectorAll("canvas") ?? [])].filter((c) => !before.has(c));
      return true;
    },
    detach: () => {
      webgl?.dispose();
      webgl = null;
      // Freed now, not at some later garbage collection.
      for (const c of canvases) c.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
      canvases = [];
    },
  };
  return user;
}

export function TerminalView({
  open,
  active,
  focusOnOpen = true,
  onReady,
  onFailed,
  onExited,
  onInput,
  settings = DEFAULT_SETTINGS,
  theme = "dark",
  command,
  label = "terminal",
  onNotice,
  onFolder,
  onActivity,
  onMoved,
}: Props) {
  const searchRef = useRef<SearchAddon | null>(null);
  const findInput = useRef<HTMLInputElement>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  /** The link under the pointer; `top` keeps the hint off a link at the bottom. */
  const [linkHint, setLinkHint] = useState<(WebLink & { top: boolean }) | null>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const highlighterRef = useRef<OutputHighlighter | null>(null);
  /** Fits the terminal to its box, if it is on screen. */
  const refitRef = useRef(() => {});
  // `open` must not re-run the effect; keep the first one.
  const openRef = useRef(open);
  const initial = useRef({ settings, theme });
  const callbacks = useRef({ onReady, onFailed, onExited, onInput, onNotice, onFolder, onActivity, onMoved, label });
  callbacks.current = { onReady, onFailed, onExited, onInput, onNotice, onFolder, onActivity, onMoved, label };
  /** The backend terminal, once open; and whether it moved to another window. */
  const terminalRef = useRef<{ id: TerminalId | null; moved: boolean }>({ id: null, moved: false });
  // Hidden terminals report new output once, until they are shown again.
  const shown = useRef({ active, reported: false });
  shown.current.active = active;
  if (active) shown.current.reported = false;
  // Pastes that need a look first (“Warn before risky pastes”).
  const [pendingPaste, setPendingPaste] = useState<{ text: string; reasons: string[] } | null>(null);
  const warnPaste = useRef(settings.pasteWarning);
  warnPaste.current = settings.pasteWarning;
  /** Pastes into the shell, asking first when the text looks risky. */
  const pasteRef = useRef((text: string) => {
    const term = termRef.current;
    if (!term || !text) return;
    const reasons = warnPaste.current ? pasteWarnings(text) : [];
    if (reasons.length > 0) setPendingPaste({ text, reasons });
    else term.paste(text);
  });

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    const s = initial.current.settings;
    // Links open only with Cmd/Ctrl+click, and pointing at one shows where it
    // leads (output is untrusted; the backend accepts http(s) only).
    const activate = (event: MouseEvent, uri: string) =>
      followLink(event, uri, (href) => void openWebLink(href).catch(() => {}));
    const hover = (event: MouseEvent, uri: string) => {
      const link = webLink(uri);
      const box = host.getBoundingClientRect();
      setLinkHint(link && { ...link, top: event.clientY > box.bottom - 60 });
    };
    const leave = () => setLinkHint(null);
    const term = new Terminal({
      cursorBlink: s.cursorBlink,
      cursorStyle: s.cursorStyle,
      fontFamily: fontStack(s.fontFamily),
      fontSize: s.fontSize,
      lineHeight: (s.lineHeight || 100) / 100,
      scrollback: s.scrollback,
      theme: terminalTheme(initial.current.settings.terminalScheme, initial.current.theme),
      // Needed by the search addon's match decorations.
      allowProposedApi: true,
      // OSC 8 links: their text can say anything, so xterm's own handler
      // (a plain click asks, then opens) is not used.
      linkHandler: { activate, hover, leave },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    const search = new SearchAddon();
    term.loadAddon(search);
    term.loadAddon(new WebLinksAddon(activate, { hover, leave }));
    searchRef.current = search;
    term.parser.registerOscHandler(7, (data) => {
      const folder = parseOsc7(data);
      if (folder) callbacks.current.onFolder?.(folder.host, folder.path);
      return true;
    });
    term.open(host);
    const gpu = gpuUser(term);
    // Hidden tabs have zero size; fitting them would shrink the PTY.
    const refit = () => {
      if (host.offsetWidth === 0 || host.offsetHeight === 0) {
        gpuPool.hide(gpu);
        return;
      }
      gpuPool.show(gpu);
      fit.fit();
    };
    refitRef.current = refit;
    refit();
    const highlighter = new OutputHighlighter(term);
    highlighter.setWords({ bad: s.highlightBad, warn: s.highlightWarn, good: s.highlightGood });
    highlighter.setEnabled(s.highlightOutput);
    highlighterRef.current = highlighter;
    termRef.current = term;

    let id: TerminalId | null = null;
    let disposed = false;
    let exited = false;
    let startFailed = false;
    const report = (what: string) => (e: unknown) => {
      if (!disposed) term.write(`\r\n\x1b[31m[${what}: ${describeError(e)}]\x1b[0m\r\n`);
    };
    const acks = new AckBatcher<TerminalId>((tid, bytes) => {
      ackTerminal(tid, bytes).catch(report("ack failed"));
    });

    // Start on the next tick: a mount that is torn down immediately (React
    // StrictMode in development) must not open a connection nobody owns.
    let startTimer = 0;
    const opened = new Promise<TerminalId>((resolve, reject) => {
      startTimer = window.setTimeout(() => {
        openRef
          .current(
            term.cols,
            term.rows,
            (data) => {
              if (!shown.current.active && !shown.current.reported) {
                shown.current.reported = true;
                callbacks.current.onActivity?.();
              }
              if (terminalRef.current.id !== null) publishOutput(terminalRef.current.id, data);
              term.write(data, () => {
                acks.add(data.length);
                highlighter.schedule();
              });
            },
            (payload) => {
              exited = true;
              term.write(`\r\n\x1b[2m[${describeExit(payload)}]\x1b[0m\r\n`);
              callbacks.current.onExited?.(payload);
            },
          )
          .then(resolve, reject);
      }, 0);
    });
    opened.then(
      (tid) => {
        if (disposed) {
          void closeTerminal(tid).catch(() => {});
          return;
        }
        id = tid;
        terminalRef.current.id = tid;
        acks.setId(tid);
        callbacks.current.onReady?.(tid);
        // The window may have been resized while the shell was starting.
        if (term.cols && term.rows) void resizeTerminal(tid, term.cols, term.rows).catch(() => {});
      },
      (e) => {
        startFailed = true;
        if (disposed) return;
        callbacks.current.onFailed?.(e);
        const lines = connectFailureLines(e);
        term.write(`\r\n\x1b[31m${lines.join("\r\n")}\x1b[0m\r\n`);
      },
    );

    const input = new InputQueue(async (data) => writeTerminal(await opened, data), report("write failed"));

    // Input typed (or generated by xterm, e.g. replies to the cursor
    // position query ConPTY sends at startup) before the id is known is
    // queued, not dropped: on Windows the shell produces no output until
    // that reply arrives.
    const onData = onTerminalData(term, (data, typed) => {
      if (exited || startFailed) return;
      void input.push(data);
      if (typed) callbacks.current.onInput?.(data);
    });

    // Mouse reports in the encoding from before SGR (mc, old vim). Positions
    // past column 95 are bytes above 127, which the text channel would
    // change, so those are left out.
    const onBinary = term.onBinary((data) => {
      if (!exited && !startFailed && /^[\x00-\x7f]*$/.test(data)) void input.push(data);
    });

    let resizeFrame = 0;
    const onResize = term.onResize(({ cols, rows }) => {
      cancelAnimationFrame(resizeFrame);
      resizeFrame = requestAnimationFrame(() => {
        if (id !== null && !exited) resizeTerminal(id, cols, rows).catch(report("resize failed"));
      });
    });
    // Native paste (Cmd/Ctrl+V, menu) goes through the same check.
    const onPaste = (e: ClipboardEvent) => {
      const text = e.clipboardData?.getData("text/plain") ?? "";
      if (!warnPaste.current || pasteWarnings(text).length === 0) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      pasteRef.current(text);
    };
    host.addEventListener("paste", onPaste, true);
    const observer = new ResizeObserver(refit);
    observer.observe(host);

    return () => {
      disposed = true;
      clearTimeout(startTimer);
      observer.disconnect();
      host.removeEventListener("paste", onPaste, true);
      cancelAnimationFrame(resizeFrame);
      onData.dispose();
      onBinary.dispose();
      onResize.dispose();
      if (id !== null && !terminalRef.current.moved) void closeTerminal(id).catch(() => {});
      highlighter.dispose();
      refitRef.current = () => {};
      gpuPool.remove(gpu);
      term.dispose();
      termRef.current = null;
      searchRef.current = null;
    };
  }, []);

  /** Runs a terminal action (shortcut or right-click menu). */
  const runAction = (action: TerminalAction) => {
    const term = termRef.current;
    if (!term) return;
    if (action === "selectAll") {
      term.selectAll();
    } else if (action === "clear") {
      // Keeps the current line (the prompt), like Cmd+K in macOS terminals.
      term.clear();
    } else if (action === "copyAll") {
      void navigator.clipboard.writeText(bufferLines(term).join("\n")).catch(() => {});
    } else if (action === "find") {
      setFindOpen(true);
      requestAnimationFrame(() => findInput.current?.select());
    } else if (action === "move") {
      const { id } = terminalRef.current;
      const { label: name, onNotice: notify, onMoved: moved } = callbacks.current;
      if (id === null || terminalRef.current.moved) return;
      // Plain text: colors of earlier output are not kept (ADR-042).
      moveTerminalToWindow(id, name, bufferLines(term).join("\r\n")).then(
        () => {
          terminalRef.current.moved = true;
          moved?.();
        },
        (e) => notify?.(`Could not move the terminal: ${isIpcError(e) ? e.message : String(e)}`),
      );
    } else if (action === "save") {
      // Scrollback plus screen, as plain text (no escape sequences).
      const lines = bufferLines(term);
      const { label: name, onNotice: notify } = callbacks.current;
      saveTerminalOutput(name, `${lines.join("\n")}\n`).then(
        (path) => notify?.(`Terminal output saved: ${path}`),
        (e) => notify?.(`Could not save the output: ${isIpcError(e) ? e.message : String(e)}`),
      );
    } else if (action === "copy") {
      const sel = term.getSelection();
      if (sel) void navigator.clipboard.writeText(sel).catch(() => {});
    } else {
      void navigator.clipboard.readText().then((t) => pasteRef.current(t), () => {});
    }
  };
  const actionRef = useRef(runAction);
  actionRef.current = runAction;

  // Shortcut commands (find / copy / paste) for this terminal.
  useEffect(() => {
    if (command) actionRef.current(command.action);
    // Only react to new requests.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [command?.seq]);

  /** Right-click menu: where it opens and whether text is selected. */
  const [menu, setMenu] = useState<{ x: number; y: number; selection: boolean } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const closeMenu = () => {
    setMenu(null);
    termRef.current?.focus();
  };
  useEffect(() => {
    if (!menu) return;
    focusFirstItem(menuRef.current);
    const down = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) setMenu(null);
    };
    window.addEventListener("mousedown", down);
    window.addEventListener("blur", closeMenu);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("blur", closeMenu);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [menu]);

  const find = (backwards: boolean) => {
    const s = searchRef.current;
    if (!s || !query) return;
    const opts = {
      caseSensitive,
      decorations: { matchOverviewRuler: "#e6b45c", activeMatchColorOverviewRuler: "#7fd1b9", matchBackground: "#5c4a1f", activeMatchBackground: "#1f5c4a" },
    };
    if (backwards) s.findPrevious(query, opts);
    else s.findNext(query, opts);
  };

  const closeFind = () => {
    setFindOpen(false);
    searchRef.current?.clearDecorations();
    termRef.current?.focus();
  };

  // Apply setting and theme changes to the live terminal.
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.theme = terminalTheme(settings.terminalScheme, theme);
    // Padding around the canvas uses the scheme's background too.
    if (hostRef.current) hostRef.current.style.background = term.options.theme.background ?? "";
    term.options.fontSize = settings.fontSize;
    term.options.lineHeight = (settings.lineHeight || 100) / 100;
    term.options.fontFamily = fontStack(settings.fontFamily);
    term.options.cursorStyle = settings.cursorStyle;
    term.options.cursorBlink = settings.cursorBlink;
    term.options.scrollback = settings.scrollback;
    highlighterRef.current?.setWords({ bad: settings.highlightBad, warn: settings.highlightWarn, good: settings.highlightGood });
    highlighterRef.current?.setEnabled(settings.highlightOutput);
    refitRef.current();
  }, [settings, theme]);

  // Optional MobaXterm-style clipboard: copy on select, paste on right-click.
  useEffect(() => {
    const term = termRef.current;
    if (!term || !settings.copyOnSelect) return;
    const d = term.onSelectionChange(() => {
      const sel = term.getSelection();
      if (sel) void navigator.clipboard.writeText(sel).catch(() => {});
    });
    return () => d.dispose();
  }, [settings.copyOnSelect]);

  // Right-click opens the terminal menu; with "Right-click pastes" it
  // pastes instead, and Shift+right-click still opens the menu.
  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const onContext = (e: MouseEvent) => {
      e.preventDefault();
      if (settings.rightClickPaste && !e.shiftKey) {
        void navigator.clipboard.readText().then((t) => pasteRef.current(t), () => {});
        return;
      }
      const selection = !!termRef.current?.hasSelection();
      setMenu({
        x: Math.min(e.clientX, window.innerWidth - 230),
        y: Math.max(8, Math.min(e.clientY, window.innerHeight - 280)),
        selection,
      });
    };
    host.addEventListener("contextmenu", onContext);
    return () => host.removeEventListener("contextmenu", onContext);
  }, [settings.rightClickPaste]);

  const mayFocus = useRef(focusOnOpen);
  useEffect(() => {
    if (!active) {
      mayFocus.current = true;
      setLinkHint(null);
      // Gives its place in the GPU pool up before the next tab asks for one.
      refitRef.current();
      return;
    }
    const frame = requestAnimationFrame(() => {
      refitRef.current();
      // Someone moving through the tab bar with the keyboard keeps focus there.
      if (mayFocus.current && !document.activeElement?.closest('[role="tablist"]')) termRef.current?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [active]);

  return (
    <div className="terminal-wrap">
      <div ref={hostRef} className="terminal-host" />
      {linkHint && (
        <div className={`link-hint ${linkHint.top ? "top" : ""}`} aria-hidden="true">
          <strong>{linkHint.host}</strong>
          <span className="link-hint-url">{linkHint.href}</span>
          <span className="link-hint-keys">{isMacPlatform() ? "⌘" : "Ctrl"}+click to open</span>
        </div>
      )}
      {menu && (
        <div
          ref={menuRef}
          className="menu context-menu terminal-menu"
          role="menu"
          aria-label="Terminal"
          style={{ left: menu.x, top: menu.y }}
          onKeyDown={(e) => menuKeyDown(e, closeMenu)}
        >
          {(
            [
              ["copy", "Copy", !menu.selection],
              ["paste", "Paste", false],
              ["selectAll", "Select all", false],
              "sep",
              ["find", "Find…", false],
              ["copyAll", "Copy all output", false],
              ["save", "Save output to file", false],
              "sep",
              ["clear", "Clear scrollback", false],
            ] as const
          ).map((item, i) =>
            item === "sep" ? (
              // biome-ignore lint/suspicious/noArrayIndexKey: separators have no identity
              <hr key={`sep-${i}`} />
            ) : (
              <button
                key={item[0]}
                type="button"
                role="menuitem"
                aria-label={item[1]}
                disabled={item[2]}
                onClick={() => {
                  const action = item[0];
                  setMenu(null);
                  runAction(action);
                  if (action !== "find") termRef.current?.focus();
                }}
              >
                <span>{item[1]}</span>
                {MENU_KEYS[item[0]] && <kbd>{MENU_KEYS[item[0]]}</kbd>}
              </button>
            ),
          )}
        </div>
      )}
      {pendingPaste && (
        <Dialog
          title="Paste this?"
          tone="warning"
          onCancel={() => {
            setPendingPaste(null);
            termRef.current?.focus();
          }}
          actions={
            <>
              <button
                type="button"
                onClick={() => {
                  setPendingPaste(null);
                  termRef.current?.focus();
                }}
              >
                Cancel
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  const text = pendingPaste.text;
                  setPendingPaste(null);
                  termRef.current?.paste(text);
                  termRef.current?.focus();
                }}
              >
                Paste
              </button>
            </>
          }
        >
          <p>Look at it before it reaches {label}:</p>
          <ul>
            {pendingPaste.reasons.map((r) => (
              <li key={r}>{r}</li>
            ))}
          </ul>
          <pre className="paste-preview">{revealHidden(pendingPaste.text)}</pre>
          <p className="hint">Settings → Terminal → “Warn before risky pastes” turns this off.</p>
        </Dialog>
      )}
      {findOpen && (
        <form
          className="find-bar"
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            find(false);
          }}
        >
          <input
            ref={findInput}
            autoFocus
            value={query}
            placeholder="Find"
            aria-label="Find in terminal"
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") closeFind();
              if (e.key === "Enter" && e.shiftKey) {
                e.preventDefault();
                find(true);
              }
            }}
          />
          <button type="button" className="icon" aria-pressed={caseSensitive} title="Match case" aria-label="Match case"
            onClick={() => setCaseSensitive((c) => !c)}>
            Aa
          </button>
          <button type="button" className="icon" title="Previous (Shift+Enter)" aria-label="Previous match" onClick={() => find(true)}>
            ↑
          </button>
          <button type="submit" className="icon" title="Next (Enter)" aria-label="Next match">
            ↓
          </button>
          <button type="button" className="icon" title="Close (Esc)" aria-label="Close find" onClick={closeFind}>
            ×
          </button>
        </form>
      )}
    </div>
  );
}
