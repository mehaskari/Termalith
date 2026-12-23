import { type FormEvent, useCallback, useEffect, useState } from "react";
import { type Credential, deleteCredential, isIpcError, listCredentials, saveCredential } from "../terminal/api";
import { Dialog } from "./Dialog";
import { validUserName } from "./UserNameDialog";

type Editing = { id?: string; name: string; username: string; password: string; clearPassword: boolean };

const blank: Editing = { name: "", username: "", password: "", clearPassword: false };

/**
 * Shared credentials (ADR-048): a user name and password used by many
 * sessions, so a changed password is typed once. Passwords never come back
 * to the UI; a new one is saved at once in the system keychain (or the
 * master-password vault).
 */
export function CredentialsDialog({
  canSave,
  onClose,
}: {
  /** A secure password store is available. */
  canSave: boolean;
  onClose: () => void;
}) {
  const [list, setList] = useState<Credential[] | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<Credential | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const reload = useCallback(() => {
    listCredentials().then(setList, (e) => setError(isIpcError(e) ? e.message : String(e)));
  }, []);
  useEffect(reload, [reload]);

  const nameOk = !!editing?.name.trim() && editing.name.trim().length <= 100;
  const userOk = !!editing && validUserName(editing.username);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!editing || !nameOk || !userOk) return;
    setBusy(true);
    setError(null);
    try {
      await saveCredential({
        id: editing.id,
        name: editing.name.trim(),
        username: editing.username.trim(),
        password: editing.password || undefined,
        clearPassword: editing.clearPassword,
      });
      setEditing(null);
      reload();
    } catch (err) {
      setError(isIpcError(err) ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function remove(c: Credential) {
    setBusy(true);
    setError(null);
    try {
      await deleteCredential(c.id);
      setConfirmDelete(null);
      reload();
    } catch (err) {
      setError(isIpcError(err) ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  /** Back to the list; an error of the view being left does not follow. */
  const leave = (close: () => void) => {
    setError(null);
    close();
  };

  if (confirmDelete) {
    return (
      <Dialog
        key="delete"
        title="Delete credential?"
        tone="warning"
        onCancel={() => leave(() => setConfirmDelete(null))}
        actions={
          <>
            <button type="button" onClick={() => leave(() => setConfirmDelete(null))}>
              Cancel
            </button>
            <button type="button" className="danger" disabled={busy} onClick={() => void remove(confirmDelete)}>
              Delete
            </button>
          </>
        }
      >
        <p>
          <strong>{confirmDelete.name}</strong>
          {confirmDelete.hasPassword ? " and its saved password are deleted." : " is deleted."}
          {confirmDelete.sessions > 0 &&
            ` ${confirmDelete.sessions} session${confirmDelete.sessions === 1 ? "" : "s"} using it go back to their own user name and ask for a password.`}
        </p>
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
      </Dialog>
    );
  }

  if (editing) {
    return (
      <Dialog
        key="edit"
        title={editing.id ? "Edit credential" : "New credential"}
        onCancel={() => leave(() => setEditing(null))}
        actions={
          <>
            <button type="button" onClick={() => leave(() => setEditing(null))}>
              Cancel
            </button>
            <button type="submit" form="credential-form" className="primary" disabled={busy || !nameOk || !userOk}>
              Save
            </button>
          </>
        }
      >
        <form id="credential-form" className="stack" onSubmit={submit}>
          <label>
            Name
            <input
              value={editing.name}
              placeholder="e.g. Switches"
              onChange={(e) => setEditing({ ...editing, name: e.target.value })}
            />
          </label>
          <label>
            Username
            <input
              value={editing.username}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
              aria-invalid={editing.username.trim() && !userOk ? true : undefined}
              onChange={(e) => setEditing({ ...editing, username: e.target.value })}
            />
          </label>
          {editing.username.trim() && !userOk && (
            <p className="form-error" role="alert">
              No spaces, and not starting with - or /.
            </p>
          )}
          <label>
            {editing.id ? "New password (empty keeps the saved one)" : "Password (optional)"}
            <input
              type="password"
              autoComplete="new-password"
              value={editing.password}
              disabled={!canSave}
              onChange={(e) => setEditing({ ...editing, password: e.target.value, clearPassword: false })}
            />
          </label>
          {!canSave && <p className="hint">No secure password store is available, so passwords are asked when connecting.</p>}
          {editing.id && canSave && !editing.password && (
            <label className="checkbox">
              <input
                type="checkbox"
                checked={editing.clearPassword}
                onChange={(e) => setEditing({ ...editing, clearPassword: e.target.checked })}
              />
              Forget the saved password
            </label>
          )}
          <p className="hint">
            Sessions using this credential log in with its user name and password. A password typed when connecting
            and saved replaces this one for all of them.
          </p>
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
        </form>
      </Dialog>
    );
  }

  return (
    <Dialog
      key="list"
      title="Credentials"
      onCancel={onClose}
      actions={
        <>
          <button type="button" onClick={() => setEditing({ ...blank })}>
            New credential…
          </button>
          <button type="button" className="primary" onClick={onClose}>
            Done
          </button>
        </>
      }
    >
      <p className="hint">One user name and password for many sessions: change the password here once.</p>
      {list === null ? (
        <p>Loading…</p>
      ) : list.length === 0 ? (
        <p>No credentials yet.</p>
      ) : (
        <ul className="credential-list">
          {list.map((c) => (
            <li key={c.id}>
              <span className="credential-name" title={c.name}>
                {c.name}
              </span>
              <span className="credential-meta" title={c.username}>
                {c.username} · {c.hasPassword ? "password saved" : "no password"} · {c.sessions} session
                {c.sessions === 1 ? "" : "s"}
              </span>
              <button
                type="button"
                aria-label={`Edit ${c.name}`}
                onClick={() => setEditing({ id: c.id, name: c.name, username: c.username, password: "", clearPassword: false })}
              >
                Edit
              </button>
              <button type="button" className="danger" aria-label={`Delete ${c.name}`} onClick={() => setConfirmDelete(c)}>
                Delete
              </button>
            </li>
          ))}
        </ul>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </Dialog>
  );
}
