import { useEffect, useRef, useState } from "react";
import { type ImportCandidate, type SshConfigReport, isIpcError, sshConfigImport, sshConfigPreview } from "../terminal/api";
import { Dialog } from "./Dialog";
import { targetLabel } from "./sessionList";

interface Props {
  onDone: (summary: string) => void;
  onCancel: () => void;
}

/** The first names and how many more there are. */
function someNames(names: string[]): string {
  const shown = names.slice(0, 5).join(", ");
  return names.length > 5 ? `${shown} and ${names.length - 5} more` : shown;
}

/** The result in one line. */
export function importSummary(r: SshConfigReport): string {
  const parts = [`Imported ${r.created.length} session${r.created.length === 1 ? "" : "s"}`];
  if (r.skipped.length) parts.push(`skipped ${r.skipped.length} that already exist (${someNames(r.skipped)})`);
  if (r.unresolvedJumps.length) parts.push(`jump host not found for ${someNames(r.unresolvedJumps)}`);
  return `${parts.join("; ")}.`;
}

/**
 * What the import left out: the backend's own list, else the warnings of the
 * imported hosts. A setting that many hosts share is one line.
 */
export function importNotes(r: SshConfigReport, candidates: ImportCandidate[]): string[] {
  if (r.notImported.length) return r.notImported;
  const created = new Set(r.created);
  const hosts = new Map<string, string[]>();
  for (const c of candidates) {
    if (!created.has(c.alias)) continue;
    for (const w of c.warnings) {
      const names = hosts.get(w);
      if (names) names.push(c.alias);
      else hosts.set(w, [c.alias]);
    }
  }
  return [...hosts].map(([warning, names]) => `${someNames(names)}: ${warning}`);
}

export function ImportDialog({ onDone, onCancel }: Props) {
  const [candidates, setCandidates] = useState<ImportCandidate[] | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const doneRef = useRef<HTMLButtonElement>(null);
  /** After an import that left something out: the summary and every reason. */
  const [result, setResult] = useState<{ summary: string; notes: string[] } | null>(null);
  // The Import button is gone then; keep the keyboard in the dialog.
  useEffect(() => {
    if (result) doneRef.current?.focus();
  }, [result]);

  useEffect(() => {
    sshConfigPreview().then(
      (c) => {
        setCandidates(c);
        setSelected(new Set(c.map((x) => x.alias)));
      },
      (e) => setError(isIpcError(e) ? e.message : String(e)),
    );
  }, []);

  function toggle(alias: string) {
    setSelected((s) => {
      const n = new Set(s);
      if (n.has(alias)) n.delete(alias);
      else n.add(alias);
      return n;
    });
  }

  async function run() {
    setError(null);
    setBusy(true);
    try {
      const r = await sshConfigImport([...selected]);
      const summary = importSummary(r);
      const notes = importNotes(r, candidates ?? []);
      if (notes.length) setResult({ summary, notes });
      else onDone(summary);
    } catch (e) {
      setError(isIpcError(e) ? e.message : String(e));
      setBusy(false);
    }
  }

  // Once sessions are in, Esc finishes too, so the list shows them.
  const close = result ? () => onDone(result.summary) : onCancel;

  return (
    <Dialog
      title="Import from ~/.ssh/config"
      className="dialog-long"
      onCancel={close}
      actions={
        result ? (
          <button type="button" className="primary" ref={doneRef} onClick={close}>
            Done
          </button>
        ) : (
        <>
          <button type="button" onClick={onCancel}>
            Cancel
          </button>
          <button type="button" className="primary" disabled={busy || selected.size === 0} onClick={() => void run()}>
            Import {selected.size > 0 ? selected.size : ""}
          </button>
        </>
        )
      }
    >
      {error && <p className="form-error" role="alert">{error}</p>}
      {candidates === null && !error && <p className="hint">Reading ~/.ssh/config…</p>}
      {candidates?.length === 0 && <p className="hint">No concrete Host entries found in ~/.ssh/config.</p>}
      {result && (
        <div className="import-result" role="status">
          <p>{result.summary}</p>
          <p className="hint">Not imported or worth a look ({result.notes.length}):</p>
          <ul className="import-notes">
            {result.notes.map((n, i) => (
              <li key={i}>{n}</li>
            ))}
          </ul>
        </div>
      )}
      {!result && candidates && candidates.length > 0 && (
        <>
          <p className="hint">
            Imported into the “SSH config” folder. Existing session names are skipped. Passwords are never imported.
          </p>
          <ul className="import-list">
            {candidates.map((c) => (
              <li key={c.alias}>
                <label className="checkbox">
                  <input type="checkbox" checked={selected.has(c.alias)} onChange={() => toggle(c.alias)} />
                  <span className="import-name">{c.alias}</span>
                  <span className="import-target">
                    {targetLabel(c.input)} · {c.input.auth.kind === "keyFile" ? "key" : c.input.auth.kind}
                    {c.jumpAlias && ` · via ${c.jumpAlias}`}
                  </span>
                </label>
                {c.warnings.map((w) => (
                  <p key={w} className="import-warning">⚠ {w}</p>
                ))}
              </li>
            ))}
          </ul>
        </>
      )}
    </Dialog>
  );
}
