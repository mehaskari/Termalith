import type { SharedSource } from "../terminal/api";
import { Dialog } from "./Dialog";

/** What a shared file asks for beyond a login, one phrase per setting. */
export function sensitiveSettings({ sensitive: s }: Pick<SharedSource, "sensitive">): string[] {
  const n = (count: number) => `${count} session${count === 1 ? "" : "s"}`;
  return [
    s.commands ? `a command after login (${n(s.commands)})` : "",
    s.agent ? `SSH agent forwarding (${n(s.agent)})` : "",
    s.x11 ? `X11 forwarding (${n(s.x11)})` : "",
    s.legacy ? `old SSH algorithms (${n(s.legacy)})` : "",
  ].filter(Boolean);
}

/** The user has not said yet whether this file may use such settings. */
export const needsAnswer = (s: SharedSource) => s.allowed === null && sensitiveSettings(s).length > 0;

/** Asked once per shared file; Esc leaves the question for the next start. */
export function SharedSettingsDialog({
  source,
  onAnswer,
}: {
  source: SharedSource;
  onAnswer: (allow: boolean | null) => void;
}) {
  return (
    <Dialog
      title={`Allow settings from “${source.label}”?`}
      tone="warning"
      onCancel={() => onAnswer(null)}
      actions={
        <>
          <button type="button" onClick={() => onAnswer(false)}>
            Keep off
          </button>
          <button type="button" className="primary" onClick={() => onAnswer(true)}>
            Allow
          </button>
        </>
      }
    >
      <p>
        The shared session file <code>{source.location}</code> wants to use:
      </p>
      <ul>
        {sensitiveSettings(source).map((t) => (
          <li key={t}>{t}</li>
        ))}
      </ul>
      <p>
        These are off until you allow them. Allow them only if you trust everyone who can change this file: the
        answer also covers later changes to it.
      </p>
      <p className="hint">The sessions work either way. You can change this in Settings → Shared sessions.</p>
    </Dialog>
  );
}
