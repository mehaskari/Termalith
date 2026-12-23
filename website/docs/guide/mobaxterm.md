---
description: Switching from MobaXterm to Termalith — import your sessions, where each MobaXterm feature lives in Termalith, and what is different or missing.
---

# Coming from MobaXterm

Termalith covers the daily work many people use MobaXterm for (SSH with
files, remote desktops, tunnels, serial and Telnet) and runs on macOS and
Linux as well as Windows. It is an independent project, not affiliated with
MobaXterm or Mobatek.

## Move your sessions

1. In MobaXterm, right-click **User sessions** and export all sessions to a file (the
   menu item is named like *Export all sessions to file*), then save the `.mxtsessions` file.
2. In Termalith, **Import → Import sessions (JSON, MobaXterm, PuTTY,
   FileZilla)…**, then paste the file's contents.
3. SSH, SFTP, Telnet, RDP, VNC and FTP sessions arrive with their folders
   and subfolders, also those with a custom icon and those with the same
   name in several folders. SSH sessions without a user name stay without
   one, as in MobaXterm: Termalith asks for it when you connect. Serial, Mosh and other
   kinds are listed as not imported; recreate them by hand (**New session →
   Serial** for consoles).
   Passwords are never in the export, so you are asked for each one at the
   first login (tick *Save in the system keychain*). If many devices share a
   login, select them, choose **Edit… → Credential** and enter the password
   once ([Shared credentials](sessions.md#shared-credentials)).

## Where to find things

| In MobaXterm | In Termalith |
|---|---|
| Sessions sidebar, folders | Sessions list with folders, favorites, tags and search; by name or in [your own order](sessions.md#your-own-order) |
| Session without a user name (*login as:*) | Leave *Username* empty; Termalith asks when connecting ([Sessions](sessions.md#create-edit-connect)) |
| Logging in as another user once | **Connect as…** in the session's menu |
| Stored credentials | **Credential → Manage…** in the session dialog ([Shared credentials](sessions.md#shared-credentials)) |
| Editing several sessions | <kbd>Cmd</kbd>/<kbd>Ctrl</kbd>+click or <kbd>Shift</kbd>+click, then **Edit…** |
| Exporting a folder of sessions | Folder menu → **Export folder…** |
| SSH session with the SFTP browser | SSH tab → **Files** ([Files](files.md)) |
| "Follow terminal folder" | **⇣** in the Files panel |
| SFTP / FTP session | SSH session with *Files only*, or an FTPS/FTP session |
| S3 session | S3 session (AWS and S3-compatible storage) ([Files](files.md#s3-object-storage)) |
| SFTP "sudo" browsing | *Browse as root* ([Files](files.md#browse-as-root-sudo)) |
| Quick connect | Type `me@host` on the Home screen or in the command palette, or **Connect** in the rail ([Sessions](sessions.md#create-edit-connect)) |
| Shared sessions | Shared session files on a network folder ([Sessions](sessions.md#shared-session-files-team)) |
| RDP, VNC sessions | RDP/VNC sessions, inside a tab or in your client ([Remote desktop](remote-desktop.md)) |
| MobaSSHTunnel | **Tunnels** on an SSH tab ([Tunnels](ssh.md#tunnels)) |
| Session icons | **Icon** in the session dialog; folder → *Icon…* ([Sessions](sessions.md#icons)) |
| Multi-execution | **Broadcast…**, or a folder's *Open all and type into them at once*, side by side ([Terminals](terminals.md#broadcast-typing)) |
| Macros | **Macro** ([Terminals](terminals.md#macros)) |
| Split terminals | Split side by side, top and bottom, or four panes (local and SSH) |
| Detached tab | Tab menu → **Move to new window** |
| Right-click menu in the terminal, right-click to paste | The same menu; *Settings → Terminal → Right-click pastes* ([Terminals](terminals.md#find-copy-and-links)) |
| Restarting a session | Tab menu → **Reconnect** |
| SSH keepalive, proxy | *Settings → Connections* and *Proxy*; per session: its own keepalive, or *Connect directly* without the proxy ([SSH](ssh.md#jump-hosts-and-proxies)) |
| Old SSH algorithms | Asked when a device needs them, or *Allow old SSH algorithms* ([SSH](ssh.md#old-switches-and-routers)) |
| Remote monitoring bar | *Server monitor* setting ([SSH](ssh.md#server-monitor)) |
| Serial | **Serial** in the rail, or a saved **Serial** session ([Serial consoles](serial-telnet-tools.md#serial-consoles)) |
| Telnet | Telnet session, with *Log in automatically* ([Telnet](serial-telnet-tools.md#telnet)) |
| Mosh | *Connect with Mosh* in an SSH session (uses the `mosh` program on your computer) |
| Network tools (ping, port scan, WoL…) | **Tools** ([Network tools](serial-telnet-tools.md#network-tools)), with LAN scan and an iperf3 bandwidth test |
| TFTP, HTTP, FTP servers | **Tools → File servers** ([File servers](serial-telnet-tools.md#file-servers-tftp-http-ftp)) |
| Built-in Unix commands (Cygwin) | *Settings → Terminal → Unix commands in PowerShell and cmd* (Microsoft Coreutils, included) |
| Built-in X server | *Forward X11*; on Windows Termalith starts its built-in yserver, or an installed VcXsrv or Xming ([SSH](ssh.md#per-session-options)) |
| Master password | **Settings → Security**, with a lock after idle time |
| Portable edition | `TermalithData` folder next to the app ([Portable copy](passwords-and-data.md#portable-copy)) |

## What is different

- **Same app on three systems:** macOS (Apple Silicon and Intel), Windows
  and Linux, x64 and ARM.
- **Free for any use** under the MIT license, with no paid edition and no
  session limits.
- **Stricter by default:** changed host keys are refused, RDP and FTPS
  certificates are pinned, passwords go only to the system keychain, and
  old SSH algorithms are used only after you allow them.
- **Session files are JSON,** not `.mxtsessions`: Termalith reads
  MobaXterm's files but does not write them.

## Not available (yet)

- A built-in NFS server (TFTP, HTTP and FTP are in
  [Tools → File servers](serial-telnet-tools.md#file-servers-tftp-http-ftp)),
  and RSH or XDMCP sessions.
- Sound, drive sharing and file copy in RDP desktops inside Termalith (your
  own RDP client can be used instead).
- A different proxy per session (a session can only skip the common one).
- Importing MobaXterm's serial sessions.

Tell us in an [issue](https://github.com/mehaskari/Termalith/issues) which
of these matters most to you.
