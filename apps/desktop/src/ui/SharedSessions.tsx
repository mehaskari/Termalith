import { useEffect, useState } from "react";
import {
  type SharedSource,
  addSharedFile,
  addSharedUrl,
  allowSharedSource,
  isIpcError,
  listSharedSources,
  removeSharedSource,
  syncShared,
} from "../terminal/api";
import { sensitiveSettings } from "./SharedSettingsDialog";

const msg = (e: unknown) => (isIpcError(e) ? e.message : String(e));

/**
 * Settings section for shared (team) session files: a Termalith export on
 * a network share or an https:// address. Acts at once (not on Save).
 */
export function SharedSessionsSettings({ onChanged }: { onChanged: () => void }) {
  const [sources, setSources] = useState<SharedSource[]>([]);
  const [label, setLabel] = useState("");
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  const reload = () => listSharedSources().then(setSources, (e) => setNote(msg(e)));
  useEffect(() => {
    void reload();
  }, []);

  async function act(run: () => Promise<unknown>, sync = true) {
    setBusy(true);
    setNote(null);
    try {
      await run();
      if (sync) {
        const report = await syncShared();
        const failed = report.filter((r) => r.error);
        if (failed.length) setNote(failed.map((r) => `${r.label}: ${r.error}`).join("\n"));
      }
      await reload();
      onChanged();
    } catch (e) {
      setNote(msg(e));
    } finally {
      setBusy(false);
    }
  }

  const name = label.trim();
  const canAddUrl = !busy && !!name && url.trim().startsWith("https://");
  const addUrl = () =>
    void act(async () => {
      await addSharedUrl(name, url.trim());
      setLabel("");
      setUrl("");
    });
  /** Why the Add buttons are off. */
  const missing = !name
    ? "Type a folder name first, then add a file or an address."
    : url.trim() && !url.trim().startsWith("https://")
      ? "The address must start with https://."
      : null;
  return (
    <fieldset className="span-2 shared-sources">
      <legend>Shared sessions</legend>
      <p className="hint">
        Sessions from a Termalith session export on a shared folder or an https:// address appear under a folder
        with this name, read-only, and are refreshed at every start. Saved passwords stay on this computer.
      </p>
      {sources.length > 0 && (
        <>
        <ul className="shared-list">
          {sources.map((s) => (
            <li key={s.id}>
              <strong>{s.label}</strong> <code title={s.location}>{s.location}</code>{" "}
              <span className={s.lastError ? "form-error" : "hint"}>
                {`${s.sessions} session${s.sessions === 1 ? "" : "s"}`}
                {s.lastError && ` · ${s.lastError}`}
              </span>
              <button type="button" disabled={busy} aria-label={`Remove ${s.label}`} onClick={() => void act(() => removeSharedSource(s.id), false)}>
                Remove
              </button>
              {sensitiveSettings(s).length > 0 && (
                <div className="shared-allow">
                  <span className="hint">
                    {s.allowed ? "Allowed: " : "Off until you allow it: "}
                    {sensitiveSettings(s).join(", ")}
                  </span>
                  <button type="button" disabled={busy} aria-label={`${s.allowed ? "Turn off" : "Allow"} these settings of ${s.label}`}
                    onClick={() => void act(() => allowSharedSource(s.id, !s.allowed))}>
                    {s.allowed ? "Turn off" : "Allow"}
                  </button>
                </div>
              )}
            </li>
          ))}
        </ul>
        <div className="row">
          <button type="button" disabled={busy} onClick={() => void act(async () => {})}>
            Refresh now
          </button>
        </div>
        </>
      )}
      <div
        className="shared-add"
        onKeyDown={(e) => {
          // Enter adds the address; it must not save and close Settings.
          if (e.key !== "Enter" || !(e.target instanceof HTMLInputElement)) return;
          e.preventDefault();
          if (canAddUrl) addUrl();
        }}
      >
        <div className="row">
          <input value={label} placeholder="Folder name, e.g. Team" aria-label="Shared folder name"
            onChange={(e) => setLabel(e.target.value)} />
          <button type="button" disabled={busy || !name} onClick={() => void act(async () => {
            const id = await addSharedFile(name);
            if (id) setLabel("");
          })}>
            Add file…
          </button>
        </div>
        <div className="row">
          <input value={url} placeholder="https://intranet.example/termalith-sessions.json" aria-label="Shared file address"
            spellCheck={false} onChange={(e) => setUrl(e.target.value)} />
          <button type="button" disabled={!canAddUrl} onClick={addUrl}>
            Add address
          </button>
        </div>
        {missing && <p className="hint">{missing}</p>}
      </div>
      {note && <p className="form-error shared-note" role="alert">{note}</p>}
    </fieldset>
  );
}
