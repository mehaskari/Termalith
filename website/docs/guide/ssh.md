---
description: SSH in Termalith — passwords, private keys, ssh-agent and one-time codes, host keys, jump hosts, proxies, tunnels, agent and X11 forwarding, Mosh, the SSH key manager and the server monitor.
---

# SSH

## Logging in

Choose **Authentication** in the session dialog:

- **Password:** asked when you connect. Tick **Save in the system keychain**
  to store it; it is saved only after the login worked.
- **Private key file:** the full path to your key, e.g.
  `/Users/you/.ssh/id_ed25519`. If the key has a passphrase you are asked
  for it (and may save it).
- **SSH agent:** uses the keys loaded in your running `ssh-agent` (on
  Windows, the OpenSSH Authentication Agent service).

**Username** may stay empty: Termalith then asks for it at every connection
and can keep it. **Connect as…** in a session's menu logs in as another user
once. When many devices share one login, use a **Credential**. All three:
[Sessions](sessions.md#create-edit-connect) and
[Shared credentials](sessions.md#shared-credentials).

Servers that ask extra questions, such as a PAM password prompt or a
**one-time code** from an authenticator app, show them in a dialog. A
password you already entered is reused for a plain password prompt; codes
are always asked.

## Host keys

The first connection to a server shows its key fingerprint: **Trust and
connect** (remembered), **Connect once** or **Don't connect**. Keys you
already accepted in OpenSSH (`~/.ssh/known_hosts`) are trusted too.

If a server's key **changes**, Termalith refuses to connect and shows both
fingerprints. Only after the server's administrator confirms the change, use
**Remove recorded key…** and connect again.

A key that a line in `~/.ssh/known_hosts` marks as `@revoked` for a server
is always refused, for jump hosts too, even if you trusted it in Termalith
before. There is no way to accept it: ask the server's administrator for a
new host key. `@cert-authority` lines are not used.

## Old switches and routers

Older network devices often know only algorithms that modern SSH no longer
uses, such as `diffie-hellman-group1-sha1`, `3des-cbc`, `hmac-sha1` or
`ssh-rsa` host keys. Termalith leaves these out by default. When a device
offers nothing newer, Termalith says so and asks: **Connect once**,
**Always allow for this session** (saved sessions) or **Don't connect**.
The connection is still encrypted and the host key is still checked; the
algorithms are only weaker. You can also tick **Allow old SSH algorithms**
in the session dialog beforehand. A jump host uses its own session's
setting.

The modern ECDH curves (`ecdh-sha2-nistp256/384/521`) that many devices
offer work without asking.

## Jump hosts and proxies

- **Jump host:** in the session dialog choose **Connect via (jump host)**
  and another saved SSH session. Every hop's host key is checked. The jump
  host must log in without questions: with a saved user name and a saved
  password, a key or the agent. A jump host can have its own jump host.
- **Proxy:** [Settings](settings.md) → *Proxy* sends SSH and Telnet
  connections through a SOCKS5 or HTTP CONNECT proxy, optionally with a user
  name and password (kept in the system keychain). Only the first hop goes
  through the proxy; the proxy sees which server you connect to but not the
  encrypted SSH traffic. HTTP proxies receive the password in the clear
  (Basic authentication), so use one you trust.
- **Connect directly, without the proxy in Settings** (session →
  *Connection options*) lets one session skip the proxy, e.g. servers on
  your own network while everything else goes through it. FTP, FTPS and S3
  sessions cannot use the proxy and refuse to connect while one is set; with
  this ticked they connect directly. RDP and VNC never use the proxy, except
  through a jump host that does.

## Per-session options

In the session dialog under **Connection options** and **Look: icon, colors
and font**:

- **SSH keepalive:** *As in Settings* (the default) or a value for this
  session only, e.g. *Every 15 s* for a server behind a strict firewall, or
  *Off*.
- **Run after login:** one command typed into the shell when it is ready,
  e.g. `cd /var/log` or `tmux attach || tmux`.
- **Forward my SSH agent to this host:** the server may use your agent's
  keys while you are connected (for `git` or further SSH hops). Anyone with
  root on that server can use them too (not copy them), so enable it only
  for hosts you trust. Not applied to the jump host.
- **Forward X11:** graphical programs on the server open windows on your
  screen. You need a local X server: XQuartz on macOS. On Windows nothing
  needs installing: when no X server is running, Termalith starts an
  installed VcXsrv or Xming, or else the yserver included in the Windows
  installers (MIT; needs Windows 11 and a graphics driver with Vulkan 1.3,
  the keyboard layout is US). It gets a random per-run access cookie instead
  of turning access control off, so other computers cannot draw on your
  screen; Termalith checks that the server accepts that cookie and stops it
  when Termalith quits. Windows Firewall may ask once whether the X server
  may accept connections. An X server you started yourself (e.g. X410) is
  used as it is. The SSH server receives only a random substitute cookie.
  Forwarding works like `ssh -Y` (trusted): programs on the server, and
  anyone with root there, can see the other windows on that X server and what
  you type in them, so turn it on only for servers you trust.
- **Files only (SFTP, no terminal):** connecting opens the file browser
  directly.
- **Allow old SSH algorithms:** for old switches and routers, see
  [Old switches and routers](#old-switches-and-routers).
- **Look: icon, colors and font:** colors, font size and font for this session only; see
  [Terminals](terminals.md#per-session-look).

## Reconnect

If a connection drops (not when you type `exit`), the tab shows *Connection
lost. Reconnecting in 5 s…* with **Cancel**. Turn it off in
[Settings](settings.md#connections) with *Reconnect automatically*. If a tab
looks connected but hangs, right-click it and choose **Reconnect**.

A reconnected tab opens its side panel (Snippets, Tunnels or Files) and its
split panes again. The panes get new shells, the Files panel starts in its
first folder again, and tunnels ended with the old connection: start them
again in the panel.

## Tunnels

**Tunnels** on an SSH tab forwards ports through the connection:

![The Tunnels panel](../assets/screenshots/tunnels.png)

| Type | Like | What it does |
|---|---|---|
| Local forward | `ssh -L` | A port on your computer reaches a host and port seen from the server, e.g. a database. |
| Remote forward | `ssh -R` | A port on the server reaches a host and port on your side. |
| SOCKS proxy | `ssh -D` | A SOCKS5 proxy on your computer whose connections leave through the server. |

Leave *Local port* on **auto** to get a free port. Tunnels listen on
`127.0.0.1` unless you tick *Allow other machines to connect* (for remote
forwards: *Listen on all server interfaces*). They close with the tab.

## Mosh

Tick **Connect with Mosh** for a session that survives network changes
(Wi-Fi to cable, sleep and wake). Termalith runs the **mosh** program
installed on your computer (macOS: `brew install mosh`; Linux: the `mosh`
package); the server needs `mosh-server`. Mosh signs in with your system's
`ssh` and its known hosts, in the terminal, so the password is typed there
and not saved. Jump hosts and forwarding are not available with Mosh.
Duplicating or splitting a Mosh tab starts the session again, as Mosh
cannot share a connection.

## SSH keys

**Keys** in the rail on the left:

![The SSH keys dialog](../assets/screenshots/ssh-keys.png){ width="440" }

- Lists the key pairs in your `~/.ssh` folder.
- **Generate a new key…** creates an Ed25519 key, optionally with a
  passphrase.
- **Copy public key** puts the public key on the clipboard.
- **Install on server** adds it to `~/.ssh/authorized_keys` on a server you
  are connected to; the folder and file get safe permissions and a key is
  never added twice.

## Server monitor

Turn on *Server monitor under SSH terminals* in
[Settings](settings.md) to see CPU, load, memory, the root disk and network
rate under the active SSH tab. It runs a read-only command on the server
every 3 seconds and works on Linux, macOS and FreeBSD servers; on others
the bar says so. On macOS and FreeBSD the CPU value comes from `ps`.
