import { type FormEvent, useEffect, useState } from "react";
import { type Credential, type SessionInput, type SessionRecord, listCredentials } from "../terminal/api";
import { Dialog } from "./Dialog";
import { validUserName } from "./UserNameDialog";
import { parseTags } from "./sessionList";

/** The changes chosen in the dialog; `undefined` leaves a field as it is. */
export interface BulkChanges {
  username?: string;
  port?: number;
  /** "" moves to the top level. */
  folder?: string;
  /** "" removes the credential. */
  credentialId?: string;
  addTags?: string[];
}

/** A session's editable fields with `changes` applied. */
export function applyBulk(s: SessionRecord, changes: BulkChanges): SessionInput {
  const { id: _id, hasSavedSecret: _h, favorite: _f, updatedAt: _u, shared: _s, position: _p, ...input } = s;
  const next: SessionInput = { ...input };
  if (changes.username !== undefined) next.username = changes.username;
  if (changes.port !== undefined) next.port = changes.port;
  if (changes.folder !== undefined) next.folder = changes.folder || null;
  if (changes.credentialId !== undefined) {
    // Mosh logs in with its own ssh; Telnet uses one only to log in.
    const applies = !(next.protocol === "ssh" && next.mosh) && (next.protocol !== "telnet" || next.telnetLogin);
    next.credentialId = applies ? changes.credentialId || null : (next.credentialId ?? null);
  }
  if (changes.addTags?.length) {
    const have = new Set((next.tags ?? []).map((t) => t.toLowerCase()));
    next.tags = [...(next.tags ?? []), ...changes.addTags.filter((t) => !have.has(t.toLowerCase()))];
  }
  return next;
}

/**
 * Changes several sessions at once: user name, port, folder, credential and
 * tags. Only ticked fields change; the rest of each session stays as it is.
 */
export function BulkEditDialog({
  sessions,
  folders,
  onApply,
  onCancel,
}: {
  sessions: SessionRecord[];
  folders: string[];
  /** Saves the changes; resolves to the errors per session name (empty when all worked). */
  onApply: (changes: BulkChanges) => Promise<string[]>;
  onCancel: () => void;
}) {
  const [use, setUse] = useState({ username: false, port: false, folder: false, credential: false, tags: false });
  const [username, setUsername] = useState("");
  const [port, setPort] = useState("");
  const [folder, setFolder] = useState("");
  const [credentialId, setCredentialId] = useState("");
  const [tags, setTags] = useState("");
  const [credentials, setCredentials] = useState<Credential[]>([]);
  const [errors, setErrors] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    listCredentials().then(setCredentials, () => {});
  }, []);

  const portNumber = Number(port);
  const problems = [
    use.username && username.trim() && !validUserName(username) ? "User name: no spaces, not starting with - or /." : "",
    use.port && !(Number.isInteger(portNumber) && portNumber >= 1 && portNumber <= 65535) ? "Port must be 1-65535." : "",
    use.tags && parseTags(tags).length === 0 ? "Type at least one tag." : "",
  ].filter(Boolean);
  const any = Object.values(use).some(Boolean);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!any || problems.length > 0) return;
    setBusy(true);
    const failed = await onApply({
      username: use.username ? username.trim() : undefined,
      port: use.port ? portNumber : undefined,
      folder: use.folder ? folder.trim() : undefined,
      credentialId: use.credential ? credentialId : undefined,
      addTags: use.tags ? parseTags(tags) : undefined,
    });
    setBusy(false);
    setErrors(failed);
  }

  const tick = (key: keyof typeof use, label: string) => (
    <label className="checkbox">
      <input type="checkbox" checked={use[key]} onChange={(e) => setUse({ ...use, [key]: e.target.checked })} />
      {label}
    </label>
  );

  return (
    <Dialog
      title={`Edit ${sessions.length} sessions`}
      onCancel={onCancel}
      actions={
        <>
          <button type="button" onClick={onCancel}>
            {errors.length ? "Close" : "Cancel"}
          </button>
          <button type="submit" form="bulk-form" className="primary" disabled={busy || !any || problems.length > 0}>
            Apply to {sessions.length}
          </button>
        </>
      }
    >
      <form id="bulk-form" className="stack bulk-edit" onSubmit={submit}>
        <p className="hint">Tick what to change; everything else stays as it is in each session.</p>
        {tick("username", "User name")}
        {use.username && (
          <input
            aria-label="New user name"
            value={username}
            placeholder="Empty: asked when connecting (SSH)"
            spellCheck={false}
            autoCapitalize="off"
            onChange={(e) => setUsername(e.target.value)}
          />
        )}
        {tick("port", "Port")}
        {use.port && <input aria-label="New port" inputMode="numeric" value={port} onChange={(e) => setPort(e.target.value)} />}
        {tick("folder", "Folder")}
        {use.folder && (
          <>
            <input
              aria-label="New folder"
              list="bulk-folders"
              value={folder}
              placeholder="Empty: top level. Subfolders with /"
              onChange={(e) => setFolder(e.target.value)}
            />
            <datalist id="bulk-folders">
              {folders.map((f) => (
                <option key={f} value={f} />
              ))}
            </datalist>
          </>
        )}
        {tick("credential", "Credential")}
        {use.credential && (
          <select aria-label="New credential" value={credentialId} onChange={(e) => setCredentialId(e.target.value)}>
            <option value="">None (each session&apos;s own login)</option>
            {credentials.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name} ({c.username})
              </option>
            ))}
          </select>
        )}
        {tick("tags", "Add tags")}
        {use.tags && (
          <input aria-label="Tags to add" value={tags} placeholder="Comma-separated, e.g. prod, web" onChange={(e) => setTags(e.target.value)} />
        )}
        {problems.map((m) => (
          <p key={m} className="form-error">
            {m}
          </p>
        ))}
        {errors.length > 0 && (
          <div className="form-error" role="alert">
            Not changed:
            <ul>
              {errors.map((m) => (
                <li key={m}>{m}</li>
              ))}
            </ul>
          </div>
        )}
      </form>
    </Dialog>
  );
}
