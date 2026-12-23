---
description: How Termalith handles passwords, host keys, certificates, tunnels and updates, its current limits, and how to report a vulnerability privately.
---

# Security

Termalith is a tool for remote access, so it is built to be conservative by
default. This page explains what it does with your credentials and
connections, and how to report a problem.

## Reporting a vulnerability

Please report security issues **privately** through GitHub:
[Report a vulnerability](https://github.com/mehaskari/Termalith/security/advisories/new)
(Security tab of the repository). Do not open a public issue for them.

## Credentials

- Passwords and key passphrases are stored **only in the operating system's
  credential store** (macOS Keychain, Windows Credential Manager, Secret
  Service on Linux). One you type while connecting is saved only if you ask
  for it and the login succeeded.
- The password of a **shared credential** (one login used by many sessions)
  and the proxy password are saved when you enter them in their dialog, in
  the same store. The interface never gets a saved password back.
- The session database holds only an opaque reference to a stored secret.
  Exports never contain secrets, references or shared credentials.
- Secrets are never written to logs, and are not passed to other programs
  on a command line.
- Without a working credential store, passwords are asked each time and
  never persisted.
- With a **master password** (optional), saved passwords (of sessions,
  shared credentials and the proxy) are encrypted before they reach the
  keychain (XChaCha20-Poly1305 under a random key, which is itself encrypted
  with a key derived from the master password by Argon2id). The key exists in
  memory only while unlocked; saved passwords can lock again after a chosen
  idle time.
- A **portable copy** has no keychain to use: it keeps passwords in its own
  folder, and only with a master password, encrypted as above.

## Host keys and certificates

- Unknown host keys are shown with their fingerprint for confirmation.
- A **changed** key is refused; there is no "connect anyway". Removing the
  recorded key is a separate, deliberate step.
- Old SSH algorithms (SHA-1 key exchange and `ssh-rsa` signatures, DSA, CBC
  ciphers, HMAC-SHA1) are not offered. If a device knows nothing newer,
  Termalith asks; you can allow them once or for that session. The host key
  is still checked then.
- Every hop of a jump-host chain is verified.
- **RDP and FTPS certificates** are shown with their fingerprint the first
  time and pinned; a different one later is shown next to the old one and
  asks again. The password is sent only after that. RDP servers without TLS
  and FTPS servers without TLS are refused. This covers FTPS, RDP inside
  Termalith and FreeRDP on Linux; the Microsoft clients on macOS and Windows
  check certificates themselves.

## Connections

- Tunnels listen on the loopback address unless you explicitly allow other
  machines.
- Agent forwarding and X11 forwarding are off unless enabled per session,
  and never apply to jump hosts. X11 forwarding gives the server a random
  fake cookie; the real one stays on your computer.
- Channels the server opens without being asked (sessions, X11, agent,
  forwarded ports) are refused unless the matching feature is enabled.
- Telnet is marked as unencrypted wherever it appears; through a jump host
  only the last leg is unencrypted.
- FTP, FTPS and S3 cannot use the proxy in Settings. They refuse to connect
  while one is set, instead of going around it silently, unless the session
  says *Connect directly*.
- Links in terminal output open only with a modifier click, and only
  `http`/`https` links are accepted.
- Pastes that look risky (several lines, a download piped into a shell,
  hidden characters) are shown first.
- The **X server on Windows** that Termalith starts for X11 forwarding
  accepts only programs that hold a random key made for that run.
- The built-in **TFTP, HTTP and FTP servers** run only after you start
  them, share one folder, and by default answer only this computer and are
  read-only. Uploads never replace a file.

## What Termalith sends on its own

One request at startup: it asks GitHub's public releases list for the
newest version. It carries nothing about you beyond what every web request
shows (your IP address, and `Termalith` with its version). Termalith only shows a
link; it downloads and installs nothing. **Settings → Updates → Tell me when
a new version is available** turns it off. If you added
[shared session files](guide/sessions.md#shared-session-files-team), they
are read again at startup too.

There is no telemetry and no analytics. Crash reports stay on your computer
until you copy or file one, and the diagnostic report leaves out names,
addresses and secrets and is never sent by itself.

The **server monitor** is off by default. When you turn it on in Settings,
the active SSH tab runs one fixed, read-only command on that server every
3 seconds. It reads system figures (`/proc`, or `sysctl`, `ps` and similar
on macOS and FreeBSD) and runs `df`; the values stay in the app.

## What is stored unencrypted

Session names, addresses, user names, snippets and macros are stored
unencrypted in the app's database in your user folder. Recording a macro
captures everything typed, so the app warns while recording and shows the
keys before saving. Session logs are plain text and off by default.

## The app itself

- The user interface cannot run arbitrary commands: every operation is a
  typed, permission-listed command in the Rust backend. Local terminals
  start only installed shells, network tools run fixed programs with
  validated arguments.
- Remote file names are validated before anything is written locally;
  downloads never overwrite existing files.
- Imported session files are data only: every entry is checked like one you
  type, and passwords in them are ignored.
- Dependencies are checked for known vulnerabilities and license problems
  in CI (`cargo-deny`), and GitHub's code scanning and Dependabot alerts are
  enabled for the repository.

## Current limitations

- Installers are not code-signed yet.
- RDP/VNC in external clients: their security depends on those clients.
  Inside Termalith, RDP checks the server certificate you confirmed; VNC is
  unencrypted unless it goes through an SSH tunnel.
- Telnet, FTP and the built-in file servers are not encrypted. With Telnet's
  automatic login the saved password crosses the network readable, as when
  you type it.
- Anyone at the device's side of a serial cable sees what you type; there is
  no encryption or identity check on a serial line.
- HTTP proxies receive their password with Basic authentication, which is
  readable on the way to the proxy; SOCKS5 user/password is likewise
  unencrypted. Use a proxy on a network you trust.

## Known advisories in dependencies

- **glib 0.18 (GHSA-wrw7-89jp-8q8g, unsound `VariantStrIter`)**, Linux only:
  pulled in by Tauri 2 through gtk-rs 0.18, and no Tauri 2 release allows
  the fixed glib 0.20. Termalith never calls glib directly. To be revisited
  when Tauri moves to a newer gtk-rs.
