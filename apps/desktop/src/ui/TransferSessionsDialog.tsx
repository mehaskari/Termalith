import { useEffect, useRef, useState } from "react";
import { exportSessions, importSessions, isIpcError } from "../terminal/api";
import { Dialog } from "./Dialog";

interface Props {
  mode: "export" | "import";
  /** Export only this folder and its subfolders. */
  folder?: string;
  onDone: (summary: string) => void;
  onCancel: () => void;
}

/** Export (shows JSON, saves a copy in Downloads) or import (paste JSON). */
export function TransferSessionsDialog({ mode, folder, onDone, onCancel }: Props) {
  const [text, setText] = useState("");
  const [savedTo, setSavedTo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const doneRef = useRef<HTMLButtonElement>(null);
  /** After an import with entries left out: the summary and every reason. */
  const [result, setResult] = useState<{ summary: string; notImported: string[] } | null>(null);
  // The Import button is gone then; keep the keyboard in the dialog.
  useEffect(() => {
    if (result) doneRef.current?.focus();
  }, [result]);

  useEffect(() => {
    if (mode !== "export") return;
    exportSessions(folder).then(
      (r) => {
        setText(r.json);
        setSavedTo(r.savedTo);
      },
      (e) => setError(isIpcError(e) ? e.message : String(e)),
    );
  }, [mode, folder]);

  async function runImport() {
    setError(null);
    setBusy(true);
    try {
      const r = await importSessions(text);
      const parts = [`Imported ${r.created.length} session${r.created.length === 1 ? "" : "s"}`];
      if (r.skipped.length) parts.push(`skipped ${r.skipped.length} existing`);
      if (r.unresolvedJumps.length) parts.push(`jump host not found for ${r.unresolvedJumps.join(", ")}`);
      const summary = parts.join("; ") + ".";
      // Entries left out (or notes): keep the dialog open with the full list.
      if (r.notImported.length) setResult({ summary, notImported: r.notImported });
      else onDone(summary);
    } catch (e) {
      setError(isIpcError(e) ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      setError("Copy failed; select the text and copy it manually.");
    }
  }

  // Once sessions are in, Esc finishes too, so the list shows them.
  const close = result ? () => onDone(result.summary) : onCancel;

  return (
    <Dialog
      className="dialog-long"
      title={mode === "export" ? (folder ? `Export folder ${folder}` : "Export sessions") : "Import sessions"}
      onCancel={close}
      actions={
        mode === "export" ? (
          <>
            <button type="button" onClick={() => void copy()} disabled={!text}>
              {copied ? "Copied" : "Copy"}
            </button>
            <button type="button" className="primary" onClick={onCancel}>
              Done
            </button>
          </>
        ) : result ? (
          <button type="button" className="primary" ref={doneRef} onClick={close}>
            Done
          </button>
        ) : (
          <>
            <button type="button" onClick={onCancel}>
              Cancel
            </button>
            <button type="button" className="primary" disabled={busy || !text.trim()} onClick={() => void runImport()}>
              Import
            </button>
          </>
        )
      }
    >
      {!result && (
      <p className="hint">
        {mode === "export"
          ? "Sessions without passwords or keychain entries. Key files are referenced by path."
          : "Paste a Termalith session export, a MobaXterm .mxtsessions file (SSH, SFTP, Telnet, RDP, VNC and FTP sessions), PuTTY sessions exported with reg export HKCU\\Software\\SimonTatham\\PuTTY\\Sessions putty.reg (SSH and Telnet), or a FileZilla sitemanager.xml (FTP, FTPS, SFTP). Sessions already there (same name in the same folder) are skipped."}
      </p>
      )}
      {savedTo && (
        <p className="hint">
          Saved a copy to <code>{savedTo}</code>
        </p>
      )}
      {result ? (
        <div className="import-result" role="status">
          <p>{result.summary}</p>
          <p className="hint">Not imported or worth a look ({result.notImported.length}):</p>
          <ul className="import-notes">
            {result.notImported.map((n, i) => (
              <li key={i}>{n}</li>
            ))}
          </ul>
        </div>
      ) : (
      <textarea
        className="json-box"
        value={text}
        readOnly={mode === "export"}
        spellCheck={false}
        placeholder={mode === "import" ? '{ "format": "termalith-sessions", … }  or  [Bookmarks] …' : error ? "" : "Preparing…"}
        onChange={(e) => setText(e.target.value)}
        aria-label={mode === "export" ? "Exported sessions" : "Sessions to import"}
      />
      )}
      {error && <p className="form-error" role="alert">{error}</p>}
    </Dialog>
  );
}
