# Changelog

## 1.0.0 (2026-12-24)

The first version with a promise: [what stays compatible](compatibility.md)
in every 1.x version.

- **Security: shared session files ask before they get more than a login.** A
  command after login, SSH agent forwarding, X11 forwarding and old SSH
  algorithms from a shared file stay off until you allow them, once per file.
  This also applies to files you already use: Termalith turns these settings
  off and asks at the next start.
- **Security: revoked host keys are refused.** A key marked `@revoked` in
  `~/.ssh/known_hosts` is never accepted, for jump hosts too.
- **Security: master password.** If the system keychain refuses to update a
  password while you set a master password, Termalith shows it and tries
  again at every unlock. If you set yours with an older version on macOS,
  only shared credentials are checked at unlock, as macOS may ask about each
  password it reads: turn the master password off and on once to check all.
- **Security: file servers.** A client that stops reading or answering no
  longer keeps its place: HTTP ends it after five minutes, TFTP after two.
- **Fixed: S3 transfers longer than a minute failed.** Large files, and
  uploads on slow lines, were cut off after 60 seconds. Only a silent server
  ends a transfer now, and it is tried again from where it stopped. Uploads
  above 78 GB work too.
- **Fixed: embedded RDP could freeze the whole app** while the remote desktop
  was being resized. The changed part of the screen is also sent more
  precisely, and embedded VNC redraws the full screen much faster.
- **Fixed: trying a cancelled download again could replace another file**
  that had taken its name meanwhile.
- **Fixed: FTP.** A broken connection keeps the downloaded part, servers with
  an IPv6 address work, files whose owner or group has a space in its name
  are listed, and copying a folder stops with a message instead of leaving
  out files it cannot read.
- **Fixed: network tools.** The LAN scan no longer misses computers on macOS,
  ping and traceroute show all their output on Windows in any language and
  open no console window, and a bandwidth test ends when the network is lost.
- **Fixed:** with broadcast on, automatic replies, mouse clicks and scrolling
  in one terminal are no longer typed into the others, and macros no longer
  record them.
- **Settings from another version:** one unreadable setting no longer resets
  all of them, and if the saved proxy cannot be read, Termalith says so
  instead of connecting without it.
- **Data and session files from a newer version** are left untouched or
  refused with a clear reason. A key path from another system no longer
  refuses the whole file.
- **Improved:** a session in a shared file that cannot be used keeps its last
  state and saved password, and Settings says what is wrong.
- **Improved:** the window no longer freezes while Termalith looks for serial
  ports and remote desktop clients.
- **Improved:** in the session list, sessions and folders have icons of the
  same size, in one column.
- **Improved:** a reconnected tab keeps its name, starts its tunnels again on
  the same ports and opens its side panel and split panes again.
- **Improved:** after importing `~/.ssh/config`, Termalith lists the settings
  it did not take over.
- **Fixed:** the server monitor keeps going after a slow answer, the mouse
  works in older terminal programs such as `mc`, and VNC keys no longer stick
  when Shift is released first.

## 0.8.2 (2026-12-23)

- **Security: the master password now covers shared credentials.** In 0.8.0
  and 0.8.1 setting a master password left the passwords of shared
  credentials unencrypted in the system keychain, turning it off made
  the ones saved meanwhile unreadable, and *Forgot the master password*
  kept them. They are now treated like every other saved password; ones left
  unencrypted are encrypted the next time you unlock.
- **Fixed: one session could change or delete a shared credential's
  password.** Changing a session's login method, *Connect as…* with **Save as
  this session's user name**, and saving a key file's passphrase now touch
  only that session. *Connect as…* another user never tries a password saved
  for someone else.
- **Security: a saved password stays with its server.** If a shared session
  file changes a session's address, port, protocol, kind of login or jump host,
  the saved password is deleted and asked again, instead of being sent to the
  new place.
- **Security: safer file servers.** An HTTP share without a login answers only
  to its IP address or a local computer name, so a web page cannot reach it
  through your browser. After five wrong logins HTTP and FTP make that address
  wait. Silent connections are closed, and uploaded web pages open isolated
  from the share.
- **Security, smaller points:** while a private file is replaced over SFTP its
  new content is never readable by other users of the server; unusual
  characters in a host are refused for Mosh and external viewers; the data
  folder is private on macOS and Linux; the update check and shared files
  never follow a redirect to plain HTTP.
- **Fixed:** an FTP server that accepts the connection but says nothing was
  waited for without limit. After a minute Termalith gives up and names the
  usual reason, a missing *Implicit TLS*.
- **Fixed:** editing another user's file as root made root its owner.
- **Fixed:** a "One-time password" question was answered with the saved
  password. You are asked for the code now.
- **Fixed:** serial settings, keepalive and *Connect directly* of sessions in a
  shared file were ignored.
- **Fixed:** a new credential whose password could not be saved stayed in the
  list, so saving it again failed with "already used".
- **Fixed: importing a Termalith export lost sessions** whose name was also
  used in another folder. Only a session with the same name in the same folder
  is skipped now.
- **Fixed:** an export containing an S3 or Telnet session whose user name comes
  from a shared credential could not be imported at all.
- **Fixed:** on Windows in languages other than English, a serial port used by
  another program was reported as missing.
- **Large session lists and folders respond much faster.** With thousands of
  sessions, switching tabs and dragging no longer wait for the whole list; a
  folder with thousands of files stays quick while you type and transfer.
- **Faster transfers to distant servers.** Folders with many small files
  arrive several times faster over SFTP, and uploads from a file browser
  session are faster too.
- **Fixed: SFTP transfers failed with a timeout on slow lines** (below about
  400 KiB/s).
- **A server that does not answer is reported sooner:** after about 20
  seconds, also behind a proxy or jump host; one that accepts the connection
  but stays silent, after a minute.
- **Imports are faster and all or nothing.** An entry that cannot be saved is
  named and nothing is imported; a jump host that cannot be linked is reported
  and no longer stops the import. Large imports, exports and saving terminal
  output no longer freeze the window.
- **Terminals:** with many open, the first ones no longer go blank for
  seconds. Copied, saved and moved output keeps wrapped lines whole. Keyword
  colors go on in long and continuous output; the newest 1,000 colored words
  are kept.
- **Links in terminal output** open only with Cmd/Ctrl+click, whatever kind
  they are, and pointing at one shows the address it really leads to.
- **Remote desktop:** keys no longer stay pressed after you switch away, fast
  typing loses nothing, and trackpad scrolling is calmer.
- **Asks first:** opening more than 10 sessions at once, *Close others* while
  connections are open (with *Ask before closing a connected tab*), closing a
  connected Mosh tab, and deleting a snippet or macro.
- **Tabs:** an automatic reconnect keeps the tab's place and no longer takes
  the focus from the terminal you type in. Duplicating or splitting a Mosh tab
  opens the session again.
- **Fixed:** *Import sessions* on the Home screen did not fit its button.
- **Dialogs:** the buttons stay visible in small windows, everything can be
  reached with the keyboard, and contrast is better. <kbd>Esc</kbd> in
  Credentials no longer closes the session editor behind it, and
  <kbd>Enter</kbd> in the master password and shared session fields no longer
  closes Settings.
- **Fixed:** unlocking saved passwords from Settings reloaded the window.
- **Fixed:** a finished upload took you back to its folder.
- **Fixed:** Telnet's automatic login did not work with only a shared
  credential.
- **Fixed:** typing in a terminal's own window did not keep saved passwords
  from locking; sessions outside folders could not be sorted by name again.
- **Documentation:** the user guide, website and README are checked against
  the app and completed: more troubleshooting (serial consoles included),
  backup and moving to another computer, what is stored where, and the 0.8
  features. New: `CONTRIBUTING.md` and a security policy on GitHub.

## 0.8.1 (2026-12-23)

- **Fixed: typing could lag on switches and other slow devices.** SSH now
  sends every key at once instead of letting the system hold it back until
  the device confirmed the previous one. On serial consoles a key no longer
  waits until the one before it has left the cable, and on Windows no
  longer for a pending read. Keys typed while a connection is busy are sent
  together, so they never queue up one by one.

- **Security updates.** RSA keys are now handled by the stable `rsa` 0.10,
  which fixes the "Marvin" timing weakness in private-key operations. The
  SSH library (russh 0.66) also rejects a server whose host key or signature
  is not of the negotiated type. The P-521 and JSON libraries are updated
  for published advisories; P-521 SSH keys used in Termalith do not need to
  be replaced.

## 0.8.0 (2026-12-05)

- **Sort sessions by hand.** Drag a session above or below another one to
  set the order in its folder; **Sort by name** in the folder's menu goes
  back to alphabetical order.

- **Transfers at once is a setting.** Settings → Connections → *File
  transfers at once* (1–10, default 3).

- **Export one folder.** A folder's menu has **Export folder…**: only that
  folder and its subfolders are exported (no passwords).

- **Reconnect in the tab menu** for SSH, Telnet, Mosh, serial and file
  browser tabs, also when the connection looks alive but hangs.

- **Keepalive and proxy per session.** *Connection options* has **SSH
  keepalive** (as in Settings, or a value for this session) and **Connect
  directly, without the proxy in Settings**; FTP, FTPS and S3 sessions with
  the latter connect while a proxy is set.

- **Fixed: the built-in X server on Windows could be given up too early**
  on slow computers (software graphics); it now gets 30 s to start, and
  the message quotes its own last error.

- **Saved serial sessions.** New session → **Serial** keeps the port,
  speed, data bits, parity, stop bits and flow control with a name, folder,
  tags and icon; clicking it opens the console.

- **Right-click menu in terminals:** Copy, Paste, Select all, Find, Copy
  all output, Save output to file and Clear scrollback. With *Right-click
  pastes* on, Shift+right-click opens it.

- **Select several sessions and edit them at once.** Cmd/Ctrl+click and
  Shift+click select sessions; **Edit…** changes the user name, port,
  folder or credential, or adds tags, for all of them, and they can be
  connected or deleted together.

- **Shared credentials.** Save a user name and password once as a
  credential (session editor → *Credential* → **Manage…**) and use it in
  many sessions; a changed password is entered once for all of them.
  Passwords stay in the system keychain or the master-password vault.

- **SSH user name optional, and Connect as….** A saved SSH session may
  leave the user name empty; Termalith asks for it when you connect, and
  can save it on the session. **Connect as…** in a session's menu logs in
  as another user for one connection without editing the session (the
  session's saved password is kept for its own user). MobaXterm sessions
  without a user name are now imported without one instead of getting your
  computer's user name.

## 0.7.1 (2026-12-03)

- **Fixed: MobaXterm import missed sessions.** Sessions with a custom
  icon were taken for unsupported types, the same name in another folder
  was dropped as a duplicate, and SSH sessions without a user name were
  refused. Now the session type is read from the right field, names are
  unique per folder, SSH sessions without a user get your computer's user
  name, `<default>` is not taken as a user name, subfolders are nested,
  and SFTP and FTP sessions are imported too. Importing the same file again
  adds only what is missing, also next to sessions from older imports.

## 0.7.0 (2026-12-01)

- **Clearer X server errors on Windows.** When the X server Termalith
  starts stops at once, the message now includes its own reason (for
  yserver, e.g. a missing Vulkan driver).

- **Faster session list with thousands of sessions.** Sorting is about 25×
  faster, long lists appear in steps instead of all at once, typing in the
  search box no longer waits for the list, and each row draws its action
  buttons only when you point at it or focus it.

- **File permissions over SFTP.** The file browser shows each entry's
  permissions (`rwxr-xr-x`) and **⋯ → Permissions…** changes them with
  checkboxes or a number such as `755`.

- **Uploads keep permissions.** Over SFTP a replaced file keeps its
  permissions on the server, and a new file gets the local file's (macOS
  and Linux), so scripts stay runnable.

- **This computer** in Tools lists your network interfaces and addresses
  (IPv4 and IPv6 with prefix). The LAN scan now starts with your real
  subnet instead of always guessing /24.

- **SSH keepalive setting.** *Settings → Connections → SSH keepalive*
  sets how often idle SSH connections send a keepalive (15 s to 5
  minutes, or off; 30 s as before).

- **High contrast.** With the system's increased-contrast option (macOS) or
  a contrast theme (Windows), lines, text and focus rings get stronger and
  connection lights differ by shape too.

- **Database backup before updates.** When a new version changes the
  database's layout, the old database is first copied next to it
  (`termalith.db.v<N>.bak`, the newest three are kept).

- **Telnet logs in automatically.** Tick *Log in automatically* in a Telnet
  session with a user name: Termalith types the user name and password at
  the device's `Username:` and `Password:` prompts, once, within the first
  minute. A typed password can be saved in the keychain; it is saved only
  after the device shows its command prompt.

- **Ask before quitting with open connections.** With *Ask before closing
  a connected tab* on, closing the window or quitting Termalith while
  connections are open asks first.

- **Implicit FTPS.** FTPS sessions can tick *Implicit TLS* for older
  servers that are encrypted from the first byte (port 990). The
  certificate is checked and pinned as for explicit FTPS. FileZilla sites
  with implicit FTPS are now imported.
- **Diagnostic report.** *About → Diagnostic report…* shows versions,
  settings, session counts and recent error reports for a bug report, with
  passwords, keys, tokens, addresses, host and user names removed; copy it
  or save it to a file. Nothing is sent automatically.

- **Unix commands in Windows terminals.** *Settings → Terminal → Unix
  commands in PowerShell and cmd* gives Termalith's local PowerShell and
  cmd terminals about 75 Unix commands (`ls`, `grep`, `cat`…) from the
  Microsoft Coreutils now included in the Windows installers (MIT), or from
  an installed Microsoft Coreutils, Git for Windows or MSYS2, without
  changing the system PATH.

- **Built-in X server on Windows.** The Windows installers include yserver
  (MIT): sessions with *Forward X11* now work without installing anything
  (Windows 11 with a Vulkan 1.3 graphics driver). An installed VcXsrv or
  Xming is still preferred. Termalith now checks that the X server it
  starts accepts its access cookie.

## 0.6.1 (2026-11-26)

- **Redesigned Settings.** Sections in a sidebar (Appearance, Terminal,
  Keyword colors, Connections, Proxy, Security, Shared sessions, Updates,
  Keyboard shortcuts), clear rows with an explanation for every setting,
  switches instead of check boxes, and **Search settings**. A live preview
  shows the terminal colors, font, line height, cursor and keyword colors
  before you save; *Unsaved changes* and **Reset to defaults** are new.
- **Line height.** *Settings → Appearance → Line height* adds room between
  terminal lines (110–150 %).
- **Ask before closing a connected tab.** Optional (*Settings → Terminal*):
  closing a tab whose connection is open asks first.
- **Keyboard shortcuts** are listed in Settings with this computer's keys.

## 0.6.0 (2026-11-26)

- **Import FileZilla sites.** Paste a FileZilla `sitemanager.xml` into
  *Import sessions*: FTP, FTPS and SFTP sites arrive in a *FileZilla*
  folder with their folders; passwords in the file are not imported.
- **Import PuTTY sessions.** Paste a PuTTY registry export
  (`reg export HKCU\Software\SimonTatham\PuTTY\Sessions putty.reg`)
  into *Import sessions*: SSH and Telnet sessions arrive in a *PuTTY*
  folder.
- **Server monitor for macOS and FreeBSD servers.** The monitor bar under
  SSH terminals now also works when the server is a Mac or runs FreeBSD,
  not only Linux.
- **Edit macros.** ✎ next to a macro in the Snippets panel renames it and
  edits each step's wait and keys; steps can be deleted or added. A step
  can wait for a text such as the prompt `#` before typing (macros stop
  after 60 s without it), and waits of up to 10 minutes are allowed.
- **Your own keyword colors.** With *Color keywords in terminal output*
  on, Settings takes extra words for red, yellow and green, e.g.
  `err-disabled, down` and `up`. Words now match whole, also next to a
  hyphen.
- **Lock saved passwords when idle.** With a master password, *Settings →
  Lock saved passwords after* locks them after 5 minutes to 4 hours
  without keyboard or mouse use; open connections stay open.
- **New look.** A calmer slate theme (dark and light) with a color per
  connection type, a rail on the left for Home, Connect, Local, Serial,
  Tools, Keys, Import, Settings and About, and a light on every tab and
  open session that shows connected, connecting or dropped.
- **Home screen.** Termalith now opens on Home: type a session name, a tag
  or `user@host` and press Enter to connect, use the buttons for the first
  steps, or pick a recent or favorite session. Home also shows when the last
  tab closes; **Home** in the rail brings it back.
- **Simpler session dialog.** Connection types are tiles; jump host,
  forwarding and other options, and the icon and colors, fold away until
  you need them. Settings are grouped into Look, Terminal, Connections and
  Updates.
- **Old switches and routers.** When a device offers only old SSH
  algorithms (for example `diffie-hellman-group1-sha1`, CBC ciphers,
  `ssh-rsa`), Termalith now asks instead of failing: connect once, or always
  for that session (*Allow old SSH algorithms* in the session dialog). The
  ECDH curves `ecdh-sha2-nistp256/384/521` work without asking.
- **Move a tab to its own window.** Right-click a terminal tab → **Move to
  new window**: the shell or connection keeps running in a separate window,
  for example on a second screen.
- **Fixed:** switching the proxy between SOCKS5 and HTTP in Settings no
  longer clears its user name.

## 0.5.10 (2026-11-19)

- **X11 on Windows without setup.** When a session forwards X11 and no X
  server is running, Termalith starts an installed VcXsrv or Xming itself,
  protected by a random cookie, and stops it on quit.
- **S3 object storage sessions.** Browse a bucket of AWS S3 or an
  S3-compatible service (MinIO, Cloudflare R2, Backblaze B2, Wasabi, Ceph):
  upload, download with resume, edit, rename and delete, like SFTP and FTP.
- **Many more icons.** The icon picker now offers about 190 pictures in
  groups, with search and 13 colors. Icons chosen before keep working.

## 0.5.9 (2026-11-14)

- **Browse files as root.** On SSH, **root** in the Files panel switches
  file access to root through sudo (password asked once, never saved).
- **New version notice.** When a newer Termalith is out, a small notice in
  the corner offers **Download** or **Later** (that version is not shown
  again). The startup check is now on by default for everyone, including
  existing installs; turn it off in *Settings → Tell me when a new version
  is available*. Nothing is downloaded automatically.
- **Shared session files.** *Settings → Shared sessions* reads a team's
  session export from a shared folder or an https:// address; its sessions
  appear read-only under their own folder and refresh at every start.
- **Bandwidth test.** *Tools → Bandwidth (iperf3)* measures upload or
  download speed to any iperf3 server.
- **LAN scan.** *Tools → LAN scan* lists the hosts on your subnet with
  their open common ports and hardware addresses; no administrator rights
  needed.
- **New-output dot on tabs.** A tab that got output while you were
  elsewhere shows a small dot until you open it.
- **Risky pastes are shown first.** Several lines, a trailing line break,
  `curl … | sh`, or invisible and control characters open a short check
  with the text before it reaches the shell (*Settings → Warn before
  pasting several lines or risky text*).
- **Command-line switches.** `--session NAME`, `--folder PATH`,
  `--connect "ssh …"` or a URL such as `ssh://me@host` open sessions when
  Termalith starts, e.g. from a desktop shortcut or a script.
- **Icons for sessions and folders.** Pick a picture (server, router,
  switch, firewall, database, cloud and more) and a color in the session
  dialog, or right-click a folder → *Icon…*. Session icons also show on
  their tabs.
- **Connect by typing.** Type `ssh -p 2222 me@host`, `telnet host 23`,
  `rdp admin@win` or a URL like `ssh://me@host` in the command palette
  (Cmd/Ctrl+K) or the Quick connect host field. SSH connects at once;
  other types open New session filled in.
- **Broadcast to a whole folder, side by side.** Right-click a folder →
  *Open all and type into them at once…* opens its SSH and Telnet sessions
  and broadcasts your typing to all of them. The terminals can be shown
  side by side while broadcasting, and the broadcast dialog has
  **Select all**.

## 0.5.8 (2026-11-12)

- **File servers: login for HTTP, shown for every protocol.** The new
  server form always has a *Login* section: FTP asks for a user name and
  password, HTTP can now require one (**Require a user name and password**),
  and TFTP explains that the protocol has none. Running servers show their
  login, or *none*.

## 0.5.7 (2026-11-12)

- **File servers: choose the folder and the FTP login.** The folder to share
  is shown in full before you start, with **Choose folder…** (the system
  folder dialog) and **Use default folder**; each running server shows the
  folder it shares. For FTP you can set the user name and password (empty
  password: a random one), and the running server shows both. Protocol and
  port fields line up.

## 0.5.6 (2026-11-11)

- **Built-in FTP server:** *Tools → File servers* now also offers FTP
  (port 2121), with user `termalith` and a new random password on every
  start; read-only unless uploads are allowed, never deletes, renames or
  replaces files.
- **Built-in TFTP and HTTP servers:** *Tools → File servers* shares a
  folder of this computer, e.g. to copy firmware to a switch over TFTP or to
  let a server `curl` a file. Only this computer can connect unless you
  allow other computers; uploads are off unless you turn them on, and never
  replace a file. Each server shows its addresses and recent requests.

## 0.5.5 (2026-11-10)

- **Pause and resume downloads:** ⏸ pauses a download and ▶ continues it
  where it stopped, like a download manager (SFTP, FTP and FTPS, files and
  folders). Retries after a dropped connection also continue instead of
  starting over; a file that changed on the server starts again.
- **Folder downloads start at once:** files arrive while the folder is
  still being listed, and the transfer shows how much has arrived. Large
  folders (such as a website's `public_html`) no longer stop at 10,000
  entries; a retry keeps the files already downloaded.

## 0.5.4 (2026-11-10)

- **Download folders:** *⋯ → Download folder* in the file browser saves a
  remote folder with its subfolders, over SFTP, FTP and FTPS. Before, only
  files could be downloaded.
- **Built-in RDP viewer: the remote pointer's shapes.** The pointer now
  shows the remote computer's cursor (resize arrows on window edges, text
  beam, busy), so windows can be resized by their edges. Drags keep going
  when the pointer leaves the tab.

## 0.5.3 (2026-11-10)

- **Built-in VNC viewer and RealVNC Server or macOS Screen Sharing:** servers
  that announce a newer protocol version (RealVNC 5.0, macOS 3.889) failed
  with "no configured security type is supported for RFB protocol 3.3".
  Termalith now answers them with protocol 3.8. If the server offers only
  its own account login, the message says which setting enables a VNC
  password.
- **Windows: RealVNC Viewer** is used for VNC sessions when it is installed
  (as well as TigerVNC).

## 0.5.2 (2026-11-10)

- **Windows: finding Remote Desktop Connection** no longer depends on the
  environment Termalith was started with: the Windows folder is read from
  the registry. If no client is found, the message lists every place that
  was searched.
- **RDP and VNC without a client:** when no external client is installed
  (for example a Windows image without Remote Desktop Connection), the
  session opens in the built-in viewer with a notice, instead of failing
  with "No RDP client found".

## 0.5.1 (2026-11-10)

- **Windows:** Remote Desktop Connection is found wherever Windows is
  installed (not only on `C:`), and "No RDP client found" now points to the
  built-in viewer in Settings, which needs no client.
- **New user guide:** fourteen pages with screenshots: download and
  install (which file for which computer), first connection, sessions, SSH,
  terminals, files, remote desktop, serial/Telnet/tools, passwords and your
  data, every setting, shortcuts, coming from MobaXterm, troubleshooting.
- **Download page:** the website offers the right file for your computer
  and lists every download with its size, always for the latest release.
- **Documentation stays current:** CI checks that settings, session types,
  versions and guide links match the app, and that user-facing changes come
  with guide or changelog updates.

## 0.5.0 — first release (2026-11-10)

The first stable release, after four release candidates. Free and open source
(MIT), for macOS, Windows and Linux. Added since the first preview builds:

- **VNC inside Termalith:** VNC sessions can open in a tab too (experimental).
- **Per-session look:** sessions can have their own terminal colors and font.
- **Mosh:** SSH sessions can connect with the installed Mosh client.
- **Portable copy:** a `TermalithData` folder next to the app keeps all data
  there, for running from a USB stick.
- **Master password:** optionally protect saved passwords with a password
  asked for at startup.
- **Sharp RDP on Retina screens:** the embedded viewer asks for the desktop in
  device pixels with the matching display scale, so text is sharp and keeps
  its size.
- **RDP passwords:** RDP sessions shown inside Termalith can save the
  password in the system keychain.
- **Saved passwords:** if the system keychain refuses to save a password, the
  connection stays open and the app says so; if it refuses to read one, the
  app asks for the password instead of failing.
- **Macros:** record keystrokes with their pauses and play them back.
- **Keyword colors:** an optional setting colors words such as error and
  warning in terminal output.
- **Four panes:** a tab can be split into a 2×2 grid.
- **Files follow the terminal:** the Files panel can follow the shell's
  current folder.
- **FTP and FTPS sessions:** browse, transfer, edit, rename and delete files
  in the same file browser. FTPS checks the server's certificate like RDP;
  plain FTP is not encrypted, and the session dialog says so.
- **Server monitor:** an optional bar under SSH terminals shows CPU, load,
  memory, disk and network for Linux servers.
- **Files-only sessions:** an SSH session can open straight as a file
  browser over SFTP, without a terminal. They show an SFTP badge.
- **Embedded RDP** uses the graphics pipeline (RDPEGFX) where the server
  offers it, and follows the tab's size: in place where the server
  supports resizing, otherwise by logging in again at the new size once
  you stop resizing (Windows reconnects to the same session).

### Included from the first preview

The first public build. Installers for macOS (Apple Silicon and Intel),
Windows (x64 and ARM64) and Linux (x64 and ARM64) are attached to the
release with a `SHA256SUMS.txt`; they are not code-signed with a developer
certificate yet (the Mac app is signed ad hoc). Before each release, every
installer is installed on its own system in CI and the installed app is
started.

**Terminals:** local shells in tabs and split panes with a choice of installed
shell, find, shortcuts, color schemes, copy-on-select and right-click paste
(optional), clickable links (Cmd/Ctrl+click), broadcast typing, snippets with
variables, session logs and "save output", a command palette.

**SSH:** password, key, ssh-agent and keyboard-interactive (one-time codes)
login; secrets in the OS keychain only after a successful login; strict host
keys; jump hosts; local, remote and SOCKS tunnels; X11 and
agent forwarding (opt-in); SOCKS5/HTTP proxy with optional login; startup
commands; automatic reconnect; an SSH key
manager.

**Files:** SFTP panel and file-browser tabs, uploads of files and whole
folders by drag and drop, transfer queue with retry, folders/rename/delete, a remote text editor with
conflict detection.

**Other connections:** RDP and VNC through the installed client (optionally
tunnelled; on Linux the RDP server certificate is checked by Termalith and
pinned for FreeRDP), serial consoles, Telnet (also through a jump host), network tools
(ping, traceroute, TCP check, port scan, DNS, subnet calculator,
Wake-on-LAN).

**Experimental:** RDP inside Termalith, in a tab on every system (Settings →
Show RDP sessions inside Termalith), built on IronRDP: certificate check,
NLA login, keyboard with the remote layout, mouse, text clipboard both ways.
The desktop keeps its size and is scaled to the tab (resizing the remote
desktop is not working yet).

**Sessions:** folder tree with empty folders, subfolders and drag-to-move,
favorites, tags, search, "open all"; import from `~/.ssh/config` and
MobaXterm; export/import without secrets.

**App:** keyboard navigation and screen-reader labels in the session list,
tab bar and Files panel; WCAG AA contrast in both themes; local crash
reports (never sent automatically) and a recovery screen; **Check for
updates** (manual, or at startup if enabled; links only); on macOS a guide
when the Local Network permission blocks connections.
