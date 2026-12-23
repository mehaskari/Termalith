import { type FormEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Pencil, Play, Square, Trash2 } from "lucide-react";
import { playMacro } from "../terminal/macro";
import { subscribeOutput } from "../terminal/outputTap";
import { Dialog } from "./Dialog";
import { MacroEditDialog } from "./MacroEditDialog";
import {
  type Macro,
  type Snippet,
  type SnippetInput,
  type TerminalId,
  createSnippet,
  deleteMacro,
  deleteSnippet,
  isIpcError,
  listMacros,
  listSnippets,
  updateSnippet,
  writeTerminal,
} from "../terminal/api";
import { fillSnippet, snippetVariables, terminalInput } from "./snippetText";

interface Props {
  terminalId: TerminalId;
  onClose: () => void;
  /** Changes when a macro was saved. */
  macrosVersion?: number;
}

type Mode = { kind: "list" } | { kind: "use"; snippet: Snippet } | { kind: "edit"; snippet: Snippet | null };

export function SnippetsPanel({ terminalId, onClose, macrosVersion }: Props) {
  const [snippets, setSnippets] = useState<Snippet[]>([]);
  const [macros, setMacros] = useState<Macro[]>([]);
  const [editing, setEditing] = useState<Macro | null>(null);
  const [deleting, setDeleting] = useState<{ what: "snippet" | "macro"; name: string; run: () => Promise<void> } | null>(null);
  const [playing, setPlaying] = useState<string | null>(null);
  const stop = useRef<AbortController | null>(null);
  const [mode, setMode] = useState<Mode>({ kind: "list" });
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    listSnippets().then(setSnippets, (e) => setError(isIpcError(e) ? e.message : String(e)));
  }, []);
  useEffect(refresh, [refresh]);

  const refreshMacros = useCallback(() => {
    listMacros().then(setMacros, (e) => setError(isIpcError(e) ? e.message : String(e)));
  }, []);
  useEffect(refreshMacros, [refreshMacros, macrosVersion]);
  useEffect(() => () => stop.current?.abort(), []);

  async function play(m: Macro) {
    const controller = new AbortController();
    stop.current = controller;
    setPlaying(m.id);
    setError(null);
    try {
      await playMacro(m.steps, (data) => writeTerminal(terminalId, data), controller.signal, {
        output: (listener) => subscribeOutput(terminalId, listener),
      });
    } catch (e) {
      setError(isIpcError(e) ? e.message : String(e));
    } finally {
      setPlaying(null);
    }
  }

  return (
    <section className="files-panel" aria-label="Snippets">
      <header className="files-head">
        {mode.kind !== "list" && (
          <button type="button" className="icon" aria-label="Back" title="Back" onClick={() => setMode({ kind: "list" })}>
            ←
          </button>
        )}
        <strong className="panel-title">Snippets</strong>
        {mode.kind === "list" && (
          <button type="button" className="icon" aria-label="New snippet" title="New snippet"
            onClick={() => setMode({ kind: "edit", snippet: null })}>
            +
          </button>
        )}
        <button type="button" className="icon" aria-label="Close snippets" title="Close" onClick={onClose}>
          ×
        </button>
      </header>
      {error && <p className="files-error" role="alert">{error}</p>}

      {mode.kind === "list" && (
        <ul className="files-list">
          {snippets.length === 0 && <li className="files-empty">No snippets yet. Use + to save a command.</li>}
          {snippets.map((s, i) => (
            <li key={s.id}>
              {s.folder && s.folder !== snippets[i - 1]?.folder && <h4 className="snippet-folder">{s.folder}</h4>}
              <div className="file-row">
                <button type="button" className="snippet-name" onClick={() => setMode({ kind: "use", snippet: s })} title={s.command}>
                  {s.name}
                </button>
                <button type="button" className="icon" aria-label={`Edit ${s.name}`} title="Edit"
                  onClick={() => setMode({ kind: "edit", snippet: s })}>
                  <Pencil size={13} aria-hidden="true" />
                </button>
                <button type="button" className="icon danger" aria-label={`Delete ${s.name}`} title="Delete"
                  onClick={() => setDeleting({ what: "snippet", name: s.name, run: () => deleteSnippet(s.id).then(refresh) })}>
                  <Trash2 size={13} aria-hidden="true" />
                </button>
              </div>
            </li>
          ))}
          {macros.length > 0 && <li><h4 className="snippet-folder">Macros</h4></li>}
          {macros.map((m) => (
            <li key={m.id}>
              <div className="file-row">
                <span className="snippet-name">{m.name}</span>
                {playing === m.id ? (
                  <button type="button" className="icon" aria-label={`Stop ${m.name}`} title="Stop" onClick={() => stop.current?.abort()}>
                    <Square size={12} fill="currentColor" aria-hidden="true" />
                  </button>
                ) : (
                  <button type="button" className="icon" aria-label={`Play ${m.name}`} title="Play in this terminal" disabled={playing !== null}
                    onClick={() => void play(m)}>
                    <Play size={13} aria-hidden="true" />
                  </button>
                )}
                <button type="button" className="icon" aria-label={`Edit ${m.name}`} title="Edit" onClick={() => setEditing(m)}>
                  <Pencil size={13} aria-hidden="true" />
                </button>
                <button type="button" className="icon danger" aria-label={`Delete ${m.name}`} title="Delete"
                  onClick={() => setDeleting({ what: "macro", name: m.name, run: () => deleteMacro(m.id).then(refreshMacros) })}>
                  <Trash2 size={13} aria-hidden="true" />
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}

      {deleting && (
        <Dialog
          title={`Delete ${deleting.what}?`}
          tone="warning"
          onCancel={() => setDeleting(null)}
          actions={
            <>
              <button type="button" onClick={() => setDeleting(null)}>
                Cancel
              </button>
              <button
                type="button"
                className="danger"
                onClick={() => {
                  setDeleting(null);
                  deleting.run().catch((e) => setError(String(e?.message ?? e)));
                }}
              >
                Delete
              </button>
            </>
          }
        >
          <p>
            <strong>{deleting.name}</strong> will be deleted. This cannot be undone.
          </p>
        </Dialog>
      )}
      {editing && (
        <MacroEditDialog
          macro={editing}
          onCancel={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            refreshMacros();
          }}
        />
      )}
      {mode.kind === "use" && (
        <UseSnippet snippet={mode.snippet} terminalId={terminalId} onSent={() => setMode({ kind: "list" })} />
      )}

      {mode.kind === "edit" && (
        <EditSnippet
          snippet={mode.snippet}
          onSaved={() => {
            setMode({ kind: "list" });
            refresh();
          }}
        />
      )}
    </section>
  );
}

function UseSnippet({ snippet, terminalId, onSent }: { snippet: Snippet; terminalId: TerminalId; onSent: () => void }) {
  const vars = useMemo(() => snippetVariables(snippet.command), [snippet.command]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [pressEnter, setPressEnter] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const filled = fillSnippet(snippet.command, values);
  const missing = vars.filter((v) => !(values[v] ?? "").length);

  async function send(e: FormEvent) {
    e.preventDefault();
    try {
      await writeTerminal(terminalId, terminalInput(filled, pressEnter));
      onSent();
    } catch (err) {
      setError(isIpcError(err) ? err.message : String(err));
    }
  }

  return (
    <form className="tunnel-form" onSubmit={send}>
      <strong>{snippet.name}</strong>
      {vars.map((v, i) => (
        <label key={v}>
          {v}
          <input autoFocus={i === 0} value={values[v] ?? ""} onChange={(e) => setValues((x) => ({ ...x, [v]: e.target.value }))} />
        </label>
      ))}
      <label>
        Will be typed into this terminal
        <pre className="snippet-preview">{filled}</pre>
      </label>
      <label className="checkbox">
        <input type="checkbox" checked={pressEnter} onChange={(e) => setPressEnter(e.target.checked)} />
        Press Enter (run it)
      </label>
      {error && <p className="form-error" role="alert">{error}</p>}
      <button type="submit" className="primary" disabled={missing.length > 0}>
        {missing.length ? `Fill in ${missing.join(", ")}` : pressEnter ? "Send and run" : "Send"}
      </button>
    </form>
  );
}

function EditSnippet({ snippet, onSaved }: { snippet: Snippet | null; onSaved: () => void }) {
  const [form, setForm] = useState<SnippetInput>(
    snippet ? { name: snippet.name, command: snippet.command, folder: snippet.folder } : { name: "", command: "", folder: null },
  );
  const [error, setError] = useState<string | null>(null);

  async function save(e: FormEvent) {
    e.preventDefault();
    const input = { ...form, folder: form.folder?.trim() || null };
    try {
      if (snippet) await updateSnippet(snippet.id, input);
      else await createSnippet(input);
      onSaved();
    } catch (err) {
      setError(isIpcError(err) ? err.message : String(err));
    }
  }

  return (
    <form className="tunnel-form" onSubmit={save}>
      <label>
        Name
        <input autoFocus value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
      </label>
      <label>
        Command (use {"{{name}}"} for values asked when sending)
        <textarea
          className="json-box snippet-editor"
          value={form.command}
          spellCheck={false}
          onChange={(e) => setForm({ ...form, command: e.target.value })}
        />
      </label>
      <label>
        Folder
        <input value={form.folder ?? ""} placeholder="Optional" onChange={(e) => setForm({ ...form, folder: e.target.value })} />
      </label>
      {error && <p className="form-error" role="alert">{error}</p>}
      <button type="submit" className="primary">
        Save snippet
      </button>
    </form>
  );
}
