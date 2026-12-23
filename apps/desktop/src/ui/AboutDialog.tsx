import { useState } from "react";
import icon from "../assets/icon.png";
import { type AppInfo, type UpdateInfo, checkForUpdates, isIpcError, openWebLink } from "../terminal/api";
import { Dialog } from "./Dialog";
import { DiagnosticsDialog } from "./DiagnosticsDialog";
import { REPO, SITE } from "./project";

/** Main open-source components (all MIT or MIT/Apache-2.0). */
const COMPONENTS: Array<[string, string]> = [
  ["Tauri", "MIT / Apache-2.0"],
  ["russh, russh-sftp", "Apache-2.0"],
  ["portable-pty", "MIT"],
  ["xterm.js", "MIT"],
  ["React", "MIT"],
  ["rusqlite / SQLite", "MIT / public domain"],
  ["keyring", "MIT / Apache-2.0"],
  ["serialport", "MPL-2.0"],
  ["Microsoft Coreutils (Windows)", "MIT"],
  ["yserver (Windows X server)", "MIT"],
];

/** A pre-release such as 1.0.0-rc.1; a plain 0.8.1 is a stable release. */
export function isPreview(version: string | undefined): boolean {
  return /^\d+\.\d+\.\d+-/.test(version ?? "");
}

function Link({ href, children }: { href: string; children: string }) {
  return (
    <button type="button" className="link" onClick={() => void openWebLink(href).catch(() => {})}>
      {children}
    </button>
  );
}

type Check = { kind: "idle" } | { kind: "checking" } | { kind: "done"; info: UpdateInfo } | { kind: "failed"; message: string };

/** Manual update check: shows the result and a link; installs nothing. */
function UpdateCheck() {
  const [check, setCheck] = useState<Check>({ kind: "idle" });
  const run = () => {
    setCheck({ kind: "checking" });
    checkForUpdates().then(
      (info) => setCheck({ kind: "done", info }),
      (e) => setCheck({ kind: "failed", message: isIpcError(e) ? e.message : String(e) }),
    );
  };
  return (
    <p className="about-update" aria-live="polite">
      <button type="button" onClick={run} disabled={check.kind === "checking"}>
        {check.kind === "checking" ? "Checking…" : "Check for updates"}
      </button>{" "}
      {check.kind === "done" &&
        (check.info.newer && check.info.url ? (
          <>
            Version {check.info.latest}
            {check.info.prerelease ? " (preview)" : ""} is available.{" "}
            <Link href={check.info.url}>Download</Link>
          </>
        ) : check.info.latest ? (
          <span className="hint">You have the newest version.</span>
        ) : (
          <span className="hint">No published release yet.</span>
        ))}
      {check.kind === "failed" && <span className="form-error">{check.message}</span>}
    </p>
  );
}

/** Version, links and credits. */
export function AboutDialog({ info, onClose }: { info: AppInfo | null; onClose: () => void }) {
  const [diagnostics, setDiagnostics] = useState(false);
  return (
    <Dialog
      title="About Termalith"
      onCancel={onClose}
      actions={
        <button type="button" className="primary" onClick={onClose}>
          Close
        </button>
      }
    >
      <div className="about">
        <div className="about-head">
          <img src={icon} alt="" width={64} height={64} />
          <div>
            <h3>Termalith</h3>
            <p className="about-tagline">One workspace. Every connection.</p>
            <p className="hint">
              Version {info?.version ?? "?"}
              {isPreview(info?.version) ? " (preview)" : ""}
              {info?.platform ? ` · ${info.platform}` : ""}
            </p>
          </div>
        </div>
        <UpdateCheck />
        <p>
          An open-source remote administration workstation: SSH, SFTP, RDP/VNC, tunnels, serial and Telnet
          consoles and network tools in one app.
        </p>
        <p className="about-links">
          <Link href={SITE}>Website &amp; docs</Link>
          <Link href={REPO}>Source code</Link>
          <Link href={`${REPO}/issues`}>Report a problem</Link>
          <Link href={`${REPO}/security`}>Security</Link>
        </p>
        <p>
          <button type="button" onClick={() => setDiagnostics(true)}>
            Diagnostic report…
          </button>{" "}
          <span className="hint">to attach to a bug report, with secrets removed</span>
        </p>
        {diagnostics && <DiagnosticsDialog onClose={() => setDiagnostics(false)} />}
        <details>
          <summary>Open-source components</summary>
          <ul className="about-components">
            {COMPONENTS.map(([name, license]) => (
              <li key={name}>
                {name} <span className="hint">{license}</span>
              </li>
            ))}
          </ul>
          <p className="hint">
            Every component and its license text: <Link href={`${SITE}third-party/`}>Third-party licenses</Link>
          </p>
        </details>
        <p className="hint">Released under the MIT License. © 2026 Mehdi Askari and contributors.</p>
      </div>
    </Dialog>
  );
}
