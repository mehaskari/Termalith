import { type FormEvent, useState } from "react";
import { Dialog } from "./Dialog";

export interface UserNameQuestion {
  /** Session name shown in the question. */
  target: string;
  /** Offer to save the name on the session (saved sessions you can edit). */
  canRemember: boolean;
  /** Pre-filled name, e.g. the session's own for "Connect as…". */
  initial?: string;
  /** "Connect as…" (another user) instead of a session without a user name. */
  connectAs?: boolean;
}

export interface UserNameAnswer {
  username: string;
  remember: boolean;
}

/** True for a name SSH accepts: not empty, no spaces, no leading "-" or "/". */
export function validUserName(name: string): boolean {
  const n = name.trim();
  return n.length > 0 && n.length <= 128 && !/\s/.test(n) && !/^[-/]/.test(n);
}

export function UserNameDialog({
  question,
  onAnswer,
}: {
  question: UserNameQuestion;
  onAnswer: (answer: UserNameAnswer | null) => void;
}) {
  const [username, setUsername] = useState(question.initial ?? "");
  const [remember, setRemember] = useState(false);
  const ok = validUserName(username);

  function submit(e: FormEvent) {
    e.preventDefault();
    if (ok) onAnswer({ username: username.trim(), remember: question.canRemember && remember });
  }

  return (
    <Dialog
      title={question.connectAs ? "Connect as another user" : "User name required"}
      onCancel={() => onAnswer(null)}
      actions={
        <>
          <button type="button" onClick={() => onAnswer(null)}>
            Cancel
          </button>
          <button type="submit" form="username-form" className="primary" disabled={!ok}>
            Continue
          </button>
        </>
      }
    >
      <form id="username-form" onSubmit={submit} className="stack">
        <p>
          Log in to <strong>{question.target}</strong> as:
        </p>
        <input
          autoFocus
          onFocus={(e) => e.target.select()}
          autoComplete="off"
          spellCheck={false}
          value={username}
          onChange={(e) => setUsername(e.target.value)}
          aria-label="User name"
          placeholder="User name"
        />
        {username.trim() && !ok && <p className="form-error">No spaces, and not starting with - or /.</p>}
        {question.canRemember && (
          <label className="checkbox">
            <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
            Save as this session&apos;s user name
          </label>
        )}
        {question.connectAs && !remember && (
          <p className="hint">For this connection only; the session&apos;s saved password is not used.</p>
        )}
      </form>
    </Dialog>
  );
}
