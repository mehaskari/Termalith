---
description: Files in Termalith — the SFTP panel and file browser, FTP and FTPS, drag-and-drop uploads, downloads, the transfer queue, editing and comparing remote files.
---

# Files

## Ways to open files

- **Files** on an SSH tab's toolbar opens the server's files next to the
  terminal, over the same connection.
- **Browse files (SFTP)** in an SSH session's menu, or the button on its row,
  opens a **file-browser tab** without a shell. **Open terminal** adds a
  shell on the same connection later.
- A session with **Files only (SFTP, no terminal)** always opens the file
  browser.
- **FTPS**, **FTP** and **S3** sessions open the same file browser.

![A file-browser tab](../assets/screenshots/file-browser.png)

## Moving files

- **Upload:** drop files or whole folders onto the window (the panel is
  outlined while you drag). A folder is uploaded with everything in it as
  one transfer, up to 10,000 entries; symbolic links are not followed, and a
  folder of the same name on the server is never merged or overwritten.
- **Download:** **↓** on a file saves it to your Downloads folder. For a
  folder, choose **⋯ → Download folder**: it is saved with everything in
  it (symbolic links are skipped), over SFTP, FTP and FTPS alike. Files
  start arriving at once; the transfer shows how much has arrived so far
  (the folder's total size is not known in advance). If a folder of that
  name is already in Downloads, the new one gets a number; **↻** after a
  failure keeps the files already downloaded.
- Three transfers run at once and the others wait; *Settings → Connections →
  File transfers at once* changes this (1–10). Connection errors are retried
  automatically (twice); a failed or cancelled transfer has **Retry** (↻).
- **Permissions of uploads (SFTP):** a file that replaces one on the server
  keeps the server file's permissions (a `600` configuration stays `600`),
  and a new file gets the local file's read, write and run bits on macOS and
  Linux (a script stays runnable). Files from Windows get the server's
  default.
- **Pause and resume downloads:** **⏸** pauses a running download and
  **▶** continues it where it stopped, over SFTP, FTP and FTPS (also for
  folders). Automatic retries and **Retry** after a dropped connection
  continue the same way. If the file changed on the server in the
  meantime, it is downloaded again from the start. **×** on a paused
  download discards the part already downloaded. Paused downloads last
  until Termalith is closed.
- **⏱ Transfer history** lists recent transfers of all connections (the
  last 500) with their outcome; **Clear** empties it. Only names, paths and
  sizes are kept, never file contents.

## Managing files

- **+** creates a folder; the row menu (⋯) has **Rename** and **Delete**
  (files and empty folders; there is no recursive delete, by design).
- Over SFTP every row shows its permissions (`rwxr-xr-x`, the number on
  hover), and **⋯ → Permissions…** changes them: read, write and run (for
  a folder: open) for the owner, the group and everyone else, or the number
  such as `644` or `0755`. FTP and S3 have no standard permissions, so the
  item is not shown there. Windows servers (OpenSSH for Windows) accept the
  change but keep their own file permissions.
- Type a path into the path field, or use **↑** (or
  <kbd>Alt</kbd>+<kbd>↑</kbd>, <kbd>Backspace</kbd>) for the parent folder.

## Editing and comparing

- **✎** opens a text file (UTF-8, up to 2 MiB) in an editor tab.
  <kbd>Cmd</kbd>/<kbd>Ctrl</kbd>+<kbd>S</kbd> saves it back with its
  permissions. If someone changed the file on the server meanwhile, the save
  is refused and you choose to reload or overwrite.
- **Compare…** in a file's menu, then **Compare with …** on a second file,
  shows both side by side with the differences highlighted.

## Browse as root (sudo)

On SSH connections, **root** in the Files panel's header switches file
access to root through `sudo`, for files your login user cannot read or
change (e.g. `/etc` or `/root`). Termalith asks for your sudo password
unless the server allows passwordless sudo; the password is used once and
never saved. While the red **root** badge is on, browsing, uploads,
downloads, edits, renames and deletes all run as root, so be careful.
Click it again to go back to your user.

It needs `sudo` rights on the server and its SFTP server program in a usual
place (`/usr/lib/openssh/sftp-server`, `/usr/libexec/openssh/sftp-server`,
…). Not for FTP.

## Follow the terminal's folder

The **⇣** button in the Files panel of an SSH tab makes the panel follow
the terminal's current folder. Shells that report their folder work at once;
for others Termalith offers to type one line into the terminal so that bash
or zsh reports it until the shell exits. Nothing on the server is changed.

## S3 object storage

An **S3 object storage** session browses one bucket of AWS S3 or an
S3-compatible service (MinIO, Cloudflare R2, Backblaze B2, Wasabi, Ceph)
in a file browser tab.

- **Host** is the endpoint, e.g. `s3.eu-central-1.amazonaws.com`,
  `<account>.r2.cloudflarestorage.com` or your MinIO server; **Port** 443.
- **Access key ID** goes in the session; the **secret access key** is asked
  for when connecting and can be saved in the keychain like a password.
- **Bucket** is required; **Region** may stay empty (`us-east-1`).
  **Path-style addressing** is needed by MinIO, Ceph and most self-hosted
  servers. **Use HTTPS** stays on except for a local server without TLS.
- Folders are key prefixes. **New folder** creates a hidden, empty `.keep`
  object inside it, so the folder stays when it is empty. Files can be
  uploaded (large files in parts of 8 MiB or more), downloaded (and resumed), edited,
  renamed and deleted; folders cannot be renamed, and only empty folders
  can be deleted.
- A folder that contains names with an empty part (`a//b`, made by some other
  tools) cannot be listed.
- S3 cannot use a jump host or the proxy. While a proxy is set in Settings,
  tick **Connect directly, without the proxy in Settings** in the session.

## FTP and FTPS

- **FTPS** uses explicit TLS on the FTP port (`AUTH TLS`, port 21). Tick
  **Implicit TLS** in the session for older servers that are encrypted from
  the first byte, usually on port 990. Either way you check the server's
  certificate once, as for RDP. If it changes later, Termalith shows both
  fingerprints and asks again; your password is sent only after you
  accepted the certificate. A server without TLS is refused, and data
  connections are encrypted too.
- **FTP** is not encrypted: passwords and files can be read on the network.
  Prefer SFTP or FTPS.
- Leave the user name empty for anonymous login.
- Both connect directly: no jump host, and they refuse to connect while a
  proxy is set in Settings, unless **Connect directly, without the proxy in
  Settings** is ticked in the session.
