import { type FormEvent, type ReactNode, useEffect, useState } from "react";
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
  const userOk = !username.trim() || validUserName(username);
  const portOk = Number.isInteger(portNumber) && portNumber >= 1 && portNumber <= 65535;
  const tagsOk = parseTags(tags).length > 0;
  const ready = !busy && (!use.username || userOk) && (!use.port || portOk) && (!use.tags || tagsOk);
  const any = Object.values(use).some(Boolean);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!any || !ready) return;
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

  /** A field that changes only when ticked; its input shows below the box. */
  const field = (key: keyof typeof use, label: string, input: ReactNode, problem = "") => (
    <div className="bulk-field">
      <label className="checkbox">
        <input type="checkbox" checked={use[key]} onChange={(e) => setUse({ ...use, [key]: e.target.checked })} />
        {label}
      </label>
      {use[key] && input}
      {use[key] && problem && (
        <p className="form-error" role="alert">
          {problem}
        </p>
      )}
    </div>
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
          <button type="submit" form="bulk-form" className="primary" disabled={!any || !ready}>
            Apply to {sessions.length}
          </button>
        </>
      }
    >
      <form id="bulk-form" className="stack" onSubmit={submit}>
        <p className="hint">Tick what to change; everything else stays as it is in each session.</p>
        {field(
          "username",
          "User name",
          <input
            aria-label="New user name"
            value={username}
            placeholder="Empty: asked when connecting (SSH)"
            spellCheck={false}
            autoCapitalize="off"
            aria-invalid={userOk ? undefined : true}
            onChange={(e) => setUsername(e.target.value)}
          />,
          userOk ? "" : "No spaces, and not starting with - or /.",
        )}
        {field(
          "port",
          "Port",
          <input
            aria-label="New port"
            inputMode="numeric"
            value={port}
            placeholder="1-65535"
            aria-invalid={port && !portOk ? true : undefined}
            onChange={(e) => setPort(e.target.value)}
          />,
          port && !portOk ? "Port must be 1-65535." : "",
        )}
        {field(
          "folder",
          "Folder",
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
          </>,
        )}
        {field(
          "credential",
          "Credential",
          <select aria-label="New credential" value={credentialId} onChange={(e) => setCredentialId(e.target.value)}>
            <option value="">None (each session&apos;s own login)</option>
            {credentials.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name} ({c.username})
              </option>
            ))}
          </select>,
        )}
        {field(
          "tags",
          "Add tags",
          <input
            aria-label="Tags to add"
            value={tags}
            placeholder="Comma-separated, e.g. prod, web"
            onChange={(e) => setTags(e.target.value)}
          />,
        )}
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
