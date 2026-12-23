import { useState } from "react";
import { Dialog } from "./Dialog";
import { WHAT, WHO, modeOctal, modeString, parseOctal } from "./permissions";

/**
 * Changes a remote file's permissions (SFTP): read, write and run for the
 * owner, the group and everyone else, or the octal number. Setuid, setgid
 * and sticky bits are kept as they are unless the number changes them.
 */
export function PermissionsDialog(props: {
  name: string;
  folder: boolean;
  mode: number;
  onSubmit: (mode: number) => Promise<void>;
  onCancel: () => void;
}) {
  const [mode, setMode] = useState(props.mode & 0o7777);
  const [text, setText] = useState(modeOctal(props.mode));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const toggle = (bit: number) => {
    const next = mode ^ bit;
    setMode(next);
    setText(modeOctal(next));
    setError(null);
  };
  async function submit() {
    const parsed = parseOctal(text);
    if (parsed === null) {
      setError("Enter three or four octal digits, e.g. 644 or 0755.");
      return;
    }
    setBusy(true);
    try {
      await props.onSubmit(parsed);
    } catch (e) {
      setError(String((e as { message?: string })?.message ?? e));
      setBusy(false);
    }
  }
  return (
    <Dialog
      title={`Permissions of ${props.name}`}
      onCancel={props.onCancel}
      actions={
        <>
          <button type="button" onClick={props.onCancel}>
            Cancel
          </button>
          <button type="button" className="primary" disabled={busy} onClick={() => void submit()}>
            Apply
          </button>
        </>
      }
    >
      <table className="perm-grid">
        <thead>
          <tr>
            <th scope="col" />
            {WHAT.map(([label]) => (
              <th key={label} scope="col">
                {label === "Run" && props.folder ? "Open" : label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {WHO.map(([who, shift]) => (
            <tr key={who}>
              <th scope="row">{who}</th>
              {WHAT.map(([what, bit]) => (
                <td key={what}>
                  <input
                    type="checkbox"
                    aria-label={`${who} ${what === "Run" && props.folder ? "open" : what.toLowerCase()}`}
                    checked={!!(mode & (bit << shift))}
                    onChange={() => toggle(bit << shift)}
                  />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <label className="perm-octal">
        Number
        <input
          value={text}
          inputMode="numeric"
          spellCheck={false}
          aria-invalid={parseOctal(text) === null ? true : undefined}
          onChange={(e) => {
            setText(e.target.value);
            const p = parseOctal(e.target.value);
            if (p !== null) setMode(p);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !busy) void submit();
          }}
        />
        <code className="perm-string">{modeString(parseOctal(text) ?? mode)}</code>
      </label>
      {props.folder && <p className="hint">For a folder, “Open” lets people go into it and reach the files inside.</p>}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </Dialog>
  );
}
