---
description: Save and organize connections in Termalith — session types, shared credentials, bulk edit, folders, favorites, tags, search, Quick connect, and import from MobaXterm, PuTTY, FileZilla, OpenSSH config and JSON.
---

# Sessions

A session is a saved connection: its type, host, port, user name and
options. Passwords are never part of a session; they live in the system
keychain (see [Passwords and your data](passwords-and-data.md)).

## Session types

| Type | Opens | Notes |
|---|---|---|
| **SSH** (terminal and files) | A terminal tab | Can be *Files only* (opens the file browser instead) or use [Mosh](ssh.md#mosh). |
| **RDP** (Windows desktop) | A desktop tab or your RDP client | See [Remote desktop](remote-desktop.md). |
| **VNC** (remote screen) | A desktop tab or your VNC client | Unencrypted unless tunnelled through SSH. |
| **Telnet** (old devices, unencrypted) | A terminal tab | For devices without SSH; can go through a jump host. |
| **FTPS** (files, encrypted) | A file browser tab | Explicit TLS, or implicit TLS on port 990 (*Implicit TLS*); certificate checked once and pinned. |
| **FTP** (files, unencrypted) | A file browser tab | Prefer SFTP or FTPS. |
| **Serial** (console cable) | A terminal tab | COM port or `/dev/tty…` device with speed, data bits, parity, stop bits and flow control; see [Serial consoles](serial-telnet-tools.md#serial-consoles). |
| **S3** (object storage) | A file browser tab | AWS S3 and compatible services (MinIO, Cloudflare R2, Backblaze B2, Wasabi, Ceph); see [Files](files.md#s3-object-storage). |

Local terminals, and serial consoles you do not save, are opened from the
rail on the left (**Local**, **Serial**) or the Home screen.

## Create, edit, connect

- **+** next to *Sessions* creates a session; hovering a row shows ☆
  (favorite), *Browse files* (for SSH), ✎ (edit) and ⋯ (more). The same
  menu opens with a right-click: *Connect*, *Connect as…*, *Browse files
  (SFTP)*, *Edit…*, *Duplicate*, *Add to favorites*, *Move to folder…*,
  *Forget saved password* and *Delete…*.
- Click a session, or select it and press <kbd>Enter</kbd>, to connect.
- **Select several sessions:** <kbd>Cmd</kbd>/<kbd>Ctrl</kbd>+click adds
  or removes a session, <kbd>Shift</kbd>+click selects a range. A bar above
  the list shows how many are selected; **Edit…** changes their user name,
  port, folder or credential, or adds tags, all at once (only ticked fields
  change). Right-click a selected session (or **More**) for *Connect all*,
  *Open all and type into them at once*, *Delete N sessions…* and *Clear
  selection*; <kbd>Esc</kbd> in the list clears it too. Termalith asks
  before it opens more than 10 sessions at once. Sessions from a
  [shared file](#shared-session-files-team) are read-only, so edit and
  delete leave them out.

    ![Editing three sessions at once](../assets/screenshots/bulk-edit.png){ width="440" }

- **User name optional for SSH:** leave *Username* empty and Termalith
  asks *Log in to … as:* each time you connect. Tick **Save as this
  session's user name** to keep the name you type.
- **Connect as…** in a session's menu (right-click or ⋯) logs in to an SSH
  session as another user for this connection only, without editing the
  session; the tab shows `user@session`. The session's saved password is
  not used for the other user. Tick **Save as this session's user name** to
  keep the new name: the old password is then removed, and a session with a
  [shared credential](#shared-credentials) stops using it.
- **Connect** in the rail (*Quick connect*) opens an SSH terminal without
  saving it. The host field accepts `user@host:port` or an ssh command such
  as `ssh -p 2222 -l root web1` or `ssh -i ~/.ssh/id_ed25519 me@web1`.
- **Type a connection** on the Home screen or in the command palette
  (<kbd>Cmd</kbd>+<kbd>K</kbd> on macOS,
  <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> on Windows and Linux), e.g.
  `ssh me@10.0.0.5`, `telnet 10.0.0.254 23`, `mosh me@box`,
  `sftp me@files`, `rdp admin@win`, `vnc 192.168.1.40` or a URL such as
  `ssh://me@host:2222`. **Connect** opens SSH at once (not saved); the
  other types open **New session** filled in, ready to save.

## Shared credentials

When many devices share one login (switches, routers, a team account), save
it once as a **credential** and let the sessions use it: when the password
changes, you change it in one place.

![The Credentials dialog](../assets/screenshots/credentials.png){ width="440" }

- In a session's editor, **Credential** lists your credentials; **Manage…**
  opens the list, where **New credential…** asks for a name, a user name
  and (optionally) the password. *Edit* changes them; an empty *New
  password* keeps the saved one, and *Forget the saved password* removes it.
- A session using a credential logs in with the credential's user name and
  password instead of its own (the *Username* field shows the credential's).
  It works for SSH, FTP/FTPS, S3 (user name = access key ID, password =
  secret access key), RDP and VNC, and for Telnet when *Log in
  automatically* is ticked. Mosh and serial sessions have none. A remote
  desktop client outside Termalith gets only the user name and asks for the
  password itself.
- To give many sessions the same credential, select them and use **Edit… →
  Credential** ([above](#create-edit-connect)).
- If the saved password is missing or refused, Termalith asks; with *Save
  in the system keychain* the new password replaces the credential's, for
  every session using it.
- Passwords are kept like session passwords: in the system keychain, or
  encrypted with the [master password](passwords-and-data.md#master-password).
  Credentials are not part of session exports: on another computer the
  sessions arrive with their own user name (S3 and Telnet sessions without
  one get the credential's, which they need).
- A session with a **key file** takes only the user name from the credential;
  the key's passphrase is saved with the session.
- Deleting a credential deletes its password; its sessions go back to their
  own user name.
- *Connect as…* another user does not use or replace the credential's
  password.

## Open from a shortcut or a script

Start Termalith with a switch to open sessions right away (instead of the
Home screen):

| Switch | Opens |
|---|---|
| `--session "web-01"` (or `-s`) | the saved session with that name |
| `--folder "Production/DB"` | every session in that folder and its subfolders |
| `ssh://me@10.0.0.5:2222` (also `mosh://`, `sftp://`, `ftp://`, `ftps://`, `telnet://`, `rdp://`, `vnc://`) | that connection, like the command palette: SSH at once, the others as a filled-in **New session** |
| `--connect "ssh -p 2222 me@host"` | a typed connection |
| `--local` | a local terminal with your preferred shell |

Examples: on Windows, copy the Termalith shortcut, open **Properties** and
add `--session "web-01"` after the path in **Target**; on macOS
`open -a Termalith --args --folder Production`; on Linux
`termalith-desktop --session web-01` (or the AppImage's file name). Switches
apply when Termalith starts; a running Termalith is not reused.

## Folders

- Create one with the folder button next to *Sessions*, or right-click the
  list.
- Right-click a folder (or its **⋯**) for **New session here**, **New
  subfolder**, **Open all**, **Open all and type into them at once…**,
  **Export folder…**, **Icon…**, **Rename**, **Move to folder…** and
  **Delete folder** (only when it holds no sessions). **Sort by name**
  appears after you [sorted by hand](#your-own-order).
- Drag a session or a whole folder onto another folder to move it, or onto
  empty space to move it to the top level. **Move to folder…** in the menu
  does the same without a mouse.
- In the session dialog, the **Folder** field suggests existing folders;
  `/` makes subfolders, e.g. `Production/DB`.

### Your own order

Sessions are sorted by name until you place them yourself: drag a session
onto another one to put it just above or below it (a line shows where).
That folder then keeps your order, and sessions you add later come after
the placed ones, by name. **Sort by name** in the folder's menu goes back
to alphabetical order; for sessions outside folders, right-click the empty
part of the list and choose **Sort top level by name**. Dragging is off while the search box has text, and
the order is not part of session exports.

## Icons

Give sessions and folders an icon so servers, switches, firewalls and the
rest are easy to tell apart in the list and on tabs.

- **Session:** in the session dialog, **Icon** offers about 190 pictures
  in groups (servers, computers, network, security, devices, places, files
  and apps, tools, shapes) with a search box, e.g. *router*, *database*,
  *firewall* (*brick wall*), *cloud*, *printer*, plus 13 colors.
  **By type** (the default) shows the protocol badge (SSH, RDP…) instead.
- **Folder:** right-click a folder → **Icon…**, pick a picture and a color,
  **Save**. **Folder** goes back to the plain folder picture. A folder icon
  follows the folder when it is renamed or moved.
- Tabs of a session show its icon. Session icons are included in exported
  session files; folder icons are not.

## Favorites, tags and search

- **☆** pins a session to *Favorites* at the top.
- **Tags** (comma-separated in the session dialog) appear under the session.
  Click a tag, or type `#tag` in the search box, to show only those
  sessions.
- The search box matches names, hosts, user names, folders and tags; with
  several words, all must match.

## Shared session files (team)

A team can keep one session list for everybody: export it (**Import →
Export sessions…**) to a shared folder or a web server, then on each
computer open **Settings → Shared sessions**, type a folder name (e.g.
`Team`) and click **Add file…** (pick the `.json` file) or enter an
`https://` address and click **Add address**.

- Its sessions appear under that folder, marked *shared*. They are
  read-only: **Duplicate as my session** makes your own editable copy. A
  shared credential cannot be set on them.
- Termalith reads the file again at every start (and on **Refresh now**).
  Changed sessions are updated, removed ones disappear; a file that cannot
  be read keeps the last list and Settings shows why. A single session that
  cannot be used stays as it was, and Settings names it, as it does a name
  used twice (only the first counts) and a jump host missing from the file.
- Export files never contain passwords. A password you save for a shared
  session stays on your computer and is kept when the file is read again. If
  the file changes the session's address, port, protocol, kind of login or
  jump host, Termalith asks for the password again. Favorites are always kept.
- Some settings in such a file give the server, or whoever can change the
  file, more than a login: a command after login, SSH agent forwarding, X11
  forwarding and old SSH algorithms. They stay off until you choose **Allow**.
  Termalith asks once per file, at the next start; the answer also covers
  later changes to the file. **Allow** and **Turn off** are also in
  **Settings → Shared sessions**. The sessions work either way.
- Only `https://` addresses are accepted, so the list cannot be changed on
  the way; up to 10 files or addresses. **Remove** drops the source, its
  sessions and their saved passwords.

## Import and export

**Import** in the rail on the left:

- **Import ~/.ssh/config…** reads your OpenSSH configuration and lets you
  choose hosts. Imported: `HostName`, `User`, `Port`, `IdentityFile`,
  single-hop `ProxyJump`, `ForwardAgent yes` and `ForwardX11 yes`. Anything
  else is listed per host and not imported; after the import the list
  *Not imported or worth a look* shows it again for the hosts you chose.
- **Import sessions (JSON, MobaXterm, PuTTY, FileZilla)…** accepts a
  Termalith export, the contents of a MobaXterm `.mxtsessions` file (in
  MobaXterm: right-click *User sessions* and export all sessions to a file),
  PuTTY sessions or FileZilla sites. SSH, SFTP, Telnet, RDP, VNC and FTP
  sessions from MobaXterm come with their folders and subfolders, whatever
  icon they have; the same name in different folders gives one session per
  folder. An SSH session without a user name is imported without one;
  Termalith asks for it when you connect. Serial and other kinds
  are listed as not imported; for a serial console create a **Serial**
  session.
- **PuTTY:** on Windows run
  `reg export HKCU\Software\SimonTatham\PuTTY\Sessions putty.reg`, open
  `putty.reg` in a text editor and paste its contents. SSH and Telnet
  sessions go to a *PuTTY* folder with host, port, user name, agent and X11
  forwarding and the key file. PuTTY keys (`.ppk`) must first be converted
  to OpenSSH format with PuTTYgen (*Conversions → Export OpenSSH key*); a
  key path from another computer is listed so you can choose the key again.
- **FileZilla:** paste the contents of `sitemanager.xml` (Windows:
  `%APPDATA%\FileZilla`, macOS and Linux: `~/.config/filezilla`) or of an
  export from *File → Export…*. FTP, FTPS and SFTP sites go to a
  *FileZilla* folder with FileZilla's folders below it. Sites set to "FTP
  over TLS if available" become FTPS (change them to FTP if the server has
  no TLS); implicit FTPS sites become FTPS with *Implicit TLS*. Passwords in the file
  are not imported.
- **Export sessions…** writes all sessions as JSON to your Downloads folder
  and shows the text to copy. Exports never contain passwords or keychain
  references, nor credentials, snippets, macros, settings, folder icons or
  your own order. To keep or move everything, copy the data folder instead:
  [Backup and moving to another computer](passwords-and-data.md#backup-and-moving-to-another-computer).
- **Export folder…** in a folder's menu (right-click the folder) exports
  only that folder and its subfolders, e.g. to send a colleague the devices
  of one site. The copy in Downloads is named after the folder.
- **Importing a Termalith export** skips a session if one with the same name
  is already in the same folder; the summary says which.

Files up to 5 MiB can be imported.
