---
description: How Termalith stores passwords (system keychain, optional master password), the portable copy for USB sticks, where your data lives on each system, backup and moving to another computer, and what Termalith never sends.
---

# Passwords and your data

## Saved passwords

Passwords, key passphrases and proxy passwords are kept in your system's
credential store, never in Termalith's session database, exports or logs
(only a [portable copy](#portable-copy) keeps them in its own folder,
encrypted):

| System | Store |
|---|---|
| macOS | Keychain |
| Windows | Credential Manager |
| Linux | Secret Service: GNOME Keyring, KWallet or compatible |

The entries contain `dev.termalith.credentials` and a random number, not the
server's name.

A password you type while connecting is saved only when you tick **Save in
the system keychain** and the login worked. The password of a
[shared credential](sessions.md#shared-credentials) and the proxy password
are saved when you press **Save** in their dialog. **Forget saved password**
in a session's menu removes one. If the keychain refuses to save, the
connection stays open and Termalith tells you; if it refuses to read, you are asked for the
password instead. On Linux without a Secret Service, passwords are asked
each time and never written to disk.

## Master password

**Settings → Master password** adds a second lock: saved passwords stay in
the system keychain, but encrypted with a key that only your master
password opens (Argon2id and XChaCha20-Poly1305, standard algorithms). That
covers sessions, shared credentials and the proxy.

- **Settings → Lock saved passwords after** locks them again after a
  chosen time without keyboard or mouse use in Termalith; the unlock
  question appears, and open connections stay open.
- It needs at least 8 characters. Termalith asks for it at startup. Skip the
  question (**Not now**) and servers ask for their passwords as if none were
  saved.
- **Lock now** forgets the key until you unlock again.
- If the system keychain refuses to update a saved password while you set the
  master password, Termalith says so. That password stays usable but is not
  encrypted yet; Termalith tries again each time you unlock. **Settings →
  Security** and the [diagnostic report](troubleshooting.md#diagnostic-report)
  say how many are left. On macOS, with a master password set before version
  1.0, only shared credentials are checked: turn it off and on once to check
  the others too.
- A forgotten master password cannot be recovered. **Forgot the master
  password?** deletes the saved passwords so you can start over; your
  sessions and shared credentials are kept, without passwords.

## Portable copy

To carry Termalith on a USB stick, put the app on the stick and create a
folder named **TermalithData** next to it:

- Windows: next to `termalith-desktop.exe`. There is no separate portable
  download: install Termalith once and copy its program folder
  (`%LOCALAPPDATA%\Termalith` or `C:\Program Files\Termalith`) to the stick.
  Computers without WebView2 (some Windows 10 ones) need it installed.
- Linux: next to the `.AppImage` file.
- macOS: next to `Termalith.app`.

Sessions, host keys, settings, logs and crash reports are then kept in that
folder, not on the computer. Only the system's web view keeps its cache and
a few display choices on the computer (which folders are closed, recently
used sessions by number). Passwords are saved there only after you set a
master password, encrypted with it, because the computer's keychain does
not travel with the stick; it can be changed but not turned off. A portable
copy does not read the computer's `~/.ssh/known_hosts`, so it asks about each
server's host key once.

## Where your data is

| What | macOS | Windows | Linux |
|---|---|---|---|
| **Data folder:** sessions, credentials without passwords, settings, snippets, macros, accepted certificates (`termalith.db`) and SSH host keys (`known_hosts`) | `~/Library/Application Support/local.termalith.desktop/` | `%APPDATA%\local.termalith.desktop\` | `~/.local/share/local.termalith.desktop/` |
| Crash reports | `~/Library/Logs/local.termalith.desktop/crashes/` | `%LOCALAPPDATA%\local.termalith.desktop\logs\crashes\` | `~/.local/share/local.termalith.desktop/logs/crashes/` |
| Session logs, saved output, diagnostic reports | `~/Documents/Termalith Logs/` | `Documents\Termalith Logs\` | `~/Documents/Termalith Logs/` |
| Downloads from the Files panel | your Downloads folder | your Downloads folder | your Downloads folder |

In portable mode everything except downloads is in `TermalithData` (logs in
`logs`, crash reports in `crashes`).

## Backup and moving to another computer

**Everything:** quit Termalith and copy the whole **data folder** from the
table above. On the other computer, install Termalith but do not start it
yet: create its data folder and put the copied files into it. (If Termalith
already ran there, quit it and empty its data folder first.) This also works
from one system to another, and into the `TermalithData` folder of a
portable copy.

- Saved passwords do not come along: they are in the old computer's
  keychain. Each server asks once; tick *Save in the system keychain* again,
  and enter the passwords of shared credentials under **Credential →
  Manage… → Edit**. Between portable copies they do come along, with the
  same master password.
- Paths to private key files may differ on the new computer. Copy the keys
  yourself and correct **Private key file** in those sessions.
- Do not share one data folder between two running copies of Termalith, or
  through a sync service. For a team, use
  [shared session files](sessions.md#shared-session-files-team).

**Only the sessions:** **Import → Export sessions…** and, on the other side,
**Import sessions (JSON, …)…**. What an export leaves out is listed in
[Import and export](sessions.md#import-and-export).

**After an update:** before a new version changes the database's layout,
Termalith copies the old database next to it as `termalith.db.v<N>.bak` (N
is the old layout number) and keeps the newest three. An older version does
not open a changed database ([What stays compatible](../compatibility.md)).
If an update ever loses sessions:

1. Quit Termalith and copy the data folder somewhere safe.
2. In the data folder, delete `termalith.db`, and `termalith.db-wal` and
   `termalith.db-shm` if they are there.
3. Rename the newest `termalith.db.v<N>.bak` to `termalith.db` and start
   Termalith. The previous version opens it as it was, and a newer one
   updates it again.

The database holds no passwords; those stay in the system keychain or the
master-password vault.

## What Termalith never does

- **No telemetry, no account.** Apart from the update check below,
  Termalith connects only to the hosts you choose (and reads the
  [shared session files](sessions.md#shared-session-files-team) you added).
- **No automatic updates or downloads.** At startup Termalith reads the
  latest version number from GitHub (one request, no data about you) and
  shows a small notice when there is a newer one; **Settings → Updates →
  Tell me when a new version is available** turns this off. It never
  downloads or installs anything by itself.
- **Crash reports stay local.** After a crash, the next start shows the
  report (version, system, where the error happened; no passwords or
  terminal contents). You decide whether to copy it into a GitHub issue.
- **No commands from the interface.** The app never runs a shell command
  line on your computer on its own; SSH forwarding of your agent or X11 is
  off unless you turn it on per session.

More technical detail: [Security](../security.md).
