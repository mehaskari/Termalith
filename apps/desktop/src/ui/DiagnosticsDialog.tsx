import { useEffect, useState } from "react";
import { diagnosticsReport, diagnosticsSave, isIpcError } from "../terminal/api";
import { Dialog } from "./Dialog";

/**
 * Shows the diagnostic report before it leaves the app: versions, settings
 * and session counts, recent error reports. The backend removes passwords,
 * keys, tokens, addresses, host and user names; nothing is sent anywhere.
 */
export function DiagnosticsDialog({ onClose }: { onClose: () => void }) {
  const [text, setText] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const fail = (e: unknown) => setError(isIpcError(e) ? e.message : String(e));
  useEffect(() => {
    diagnosticsReport().then(setText, fail);
  }, []);
  return (
    <Dialog
      title="Diagnostic report"
      className="diagnostics-dialog"
      onCancel={onClose}
      actions={
        <>
          <button
            type="button"
            disabled={!text}
            onClick={() =>
              void navigator.clipboard.writeText(text ?? "").then(
                () => setNote("Copied. Paste it into your bug report."),
                fail,
              )
            }
          >
            Copy
          </button>
          <button
            type="button"
            disabled={!text}
            onClick={() => void diagnosticsSave().then((path) => setNote(`Saved to ${path}`), fail)}
          >
            Save to file
          </button>
          <button type="button" className="primary" onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <p className="hint">
        For bug reports. Passwords, keys, tokens, addresses, host and user names are removed; session names
        are not included. Read it before you share it: nothing is sent automatically.
      </p>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <textarea
        className="diagnostics-text"
        readOnly
        spellCheck={false}
        aria-label="Report"
        value={text ?? "Collecting…"}
      />
      {note && (
        <p className="hint" role="status">
          {note}
        </p>
      )}
    </Dialog>
  );
}
