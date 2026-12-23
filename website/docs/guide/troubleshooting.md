---
description: Fixes for common Termalith problems — first-launch warnings, macOS local network access, old switches, SSH agent, keychain, proxy, FTPS, X11, RDP/VNC, serial consoles, restoring data and crashes.
---

# Troubleshooting

## Installing and starting

**macOS says Termalith "cannot be opened" or "is damaged".** The app is not
signed with a paid Apple certificate yet. Open it once, then use **System
Settings → Privacy & Security → Open Anyway**. If macOS calls it damaged,
the download was probably incomplete: download it again and compare the
checksum ([Verify the download](install.md#verify-the-download-optional)).

**Windows SmartScreen blocks the installer.** Click **More info → Run
anyway**. The installer is not signed with a paid certificate yet. If there
is no **Run anyway**, your organization's policy blocks unsigned programs:
ask your administrator, or compare the file with `SHA256SUMS.txt`
([how](install.md#verify-the-download-optional)) and have it allowed.

**Linux: the AppImage does not start.** Make it executable
(`chmod +x Termalith_*.AppImage`). Termalith needs WebKitGTK 4.1 and glibc
2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or newer). If it complains
about FUSE, install your distribution's FUSE 2 package (`libfuse2`), or start
it with `--appimage-extract-and-run`.

**An older version does not start after you tried a newer one.** The newer
version changed the database, and an older one cannot read it. Install the
newer version again, or put the backup it made back in place:
[After an update](passwords-and-data.md#backup-and-moving-to-another-computer).

## Connecting

### "No route to host" on macOS

…while `ssh` in Terminal works: macOS blocks apps from the local network
until you allow it. Termalith notices this and shows **Allow local network
access** with a button that opens the right page in System Settings
(Privacy & Security → Local Network). Turn Termalith on (off and on again if
it already is), then use **Restart Termalith**. Because unsigned versions
count as a new app, this can come back after an update. If it still fails,
restart the Mac once.

**"Old device: weaker security" or "the server offers only … algorithms
Termalith does not use".** The device knows only old SSH algorithms (common
on older switches and routers). Termalith asks whether to allow them; if you
declined, connect again or tick **Allow old SSH algorithms** in the session's
*Connection options*. A jump host needs it in its own session. If the second
message still appears with the box ticked, the device offers nothing that
Termalith knows: update its firmware, or use
[Telnet](serial-telnet-tools.md#telnet) or a console cable. See
[Old switches and routers](ssh.md#old-switches-and-routers).

**Typing lags on a switch, router or console.** Update to 0.8.1 or newer,
which fixes this for SSH and serial consoles. If it stays slow, the device
itself or the line is busy; a higher speed on both sides helps on a serial
line.

**The connection drops when idle.** A firewall or router in between forgets
quiet connections. Set *SSH keepalive* in
[Settings](settings.md#connections), or in the session's *Connection
options*, to *Every 15 s*. Keepalives do not help if the server ends idle
logins itself (e.g. `exec-timeout` on a switch, `TMOUT` in a shell).

**"could not load private key".** The passphrase is wrong, the path is not
the private key (without `.pub`), or the file is a PuTTY key: convert
`.ppk` files with PuTTYgen (*Conversions → Export OpenSSH key*).

**"no SSH agent is available" or "ssh-agent: …".** Start an agent and add a key
(`ssh-add`). On macOS the system agent is available to apps automatically;
on Linux, apps started from the desktop need `SSH_AUTH_SOCK` from your
session; on Windows, start the *OpenSSH Authentication Agent* service.

**Host key changed.** This can mean an attack or a reinstalled server.
Confirm the new fingerprint with the server's administrator before you use
**Remove recorded key…**.

**"jump host: … needs a saved user name" or "… needs a saved password, a key
file or the SSH agent".** A jump host must log in without questions. Give its
session a user name, and connect to it once with *Save in the system
keychain* ticked, or use a key or the agent. With a
[master password](passwords-and-data.md#master-password), unlock saved
passwords first.

**"FTP cannot use the proxy yet" or "S3 cannot use the proxy yet".** FTP,
FTPS and S3 connect directly and refuse to while a proxy is set, so nothing
bypasses it unnoticed. Tick **Connect directly, without the proxy in
Settings** in the session's *Connection options*, or choose *Direct* in
Settings → Proxy.

**FTPS: "secure connection failed" or no answer.** FTPS needs a server that
offers TLS: explicit (`AUTH TLS`, port 21) by default, or implicit (port
990) with *Implicit TLS* ticked in the session. If one does not answer,
try the other. Very old servers that know only TLS 1.0 or 1.1 cannot be
used; prefer SFTP there.

**FTPS: "Server certificate changed".** The server shows another certificate
than the one you accepted. That is normal after it was renewed. Compare the
new fingerprint with the server's administrator before you choose **Trust new
certificate**.

**S3: "access denied".** Check the access key ID, the secret access key, the
bucket's name and region, and that the key may list the bucket. Self-hosted
servers usually need **Path-style addressing**.

## Passwords

**Passwords are not saved on Linux.** Termalith needs a Secret Service
(GNOME Keyring, KWallet). Without one, passwords are asked each time and
never written to disk.

**I forgot my master password.** It cannot be recovered. In the unlock
question choose **Forgot the master password?**, then **Delete saved
passwords**, to start over; your sessions stay, and each server asks for its
password again. **Not now** leaves everything as it is.

**Termalith asks for passwords it had saved.** Saved passwords may be locked
(**Settings → Security → Unlock…**), the server may have refused the saved
one (the question says so), or the keychain refused access: on macOS choose
**Always Allow** when it asks after an update. After
[moving to another computer](passwords-and-data.md#backup-and-moving-to-another-computer)
passwords have to be entered once.

## Remote desktop and X11

**"No RDP client found" (or VNC).** Since 0.5.2 this no longer stops you:
when no client program is installed, the session opens in Termalith's
built-in viewer and a notice says so. To make the built-in viewer the
default, turn on *Show RDP and VNC inside Termalith* in
[Settings](settings.md). To use an external client instead: on Windows,
Remote Desktop Connection (`mstsc.exe`) is looked for in
`%SystemRoot%\System32` and on the `PATH` (some Windows editions and images
remove it; the Windows folder is read from the registry, and the error
lists every place searched, which helps when you report it); on macOS install
*Windows App*; on Linux install FreeRDP
(`xfreerdp`), and for VNC TigerVNC (or RealVNC Viewer on Windows).

**RDP/VNC does nothing.** With desktops in your own client, the session
dialog says which client is used; install it if it is missing. On macOS the
client keeps its own window, so Termalith cannot tell when you disconnect.
Or turn on *Show RDP and VNC inside Termalith* in Settings.

**RDP: "only offers legacy RDP security".** The server did not offer TLS,
so its identity cannot be checked and Termalith refuses to connect. On
Windows, keep the default security layer (Negotiate or SSL/TLS). On xrdp,
make sure it can read its certificate (`sudo adduser xrdp ssl-cert`), set
`security_layer=tls` or `negotiate` in `/etc/xrdp/xrdp.ini` and restart it.

**RDP: the user name or password is refused.** For a domain account fill in
**Domain** in the session. Inside Termalith, servers that accept only
Kerberos and brokers that send you to another server do not work: turn off
*Show RDP and VNC inside Termalith* to use your own client.

**RDP: "the server did not answer like an RDP server" or no connection.**
Remote Desktop must be turned on in the computer's settings (Windows Home
editions cannot be controlled this way), and the firewall must allow port
3389.

**VNC: "the server offers no login method Termalith supports".** Termalith
needs a VNC password or no password. In RealVNC Server set *Options →
Security → Authentication* to **VNC password**; on a Mac turn on *System
Settings → General → Sharing → Screen Sharing → ⓘ → VNC viewers may control
screen with password*.

**X11 windows do not appear.** On macOS install and start XQuartz (log out
and in once after installing). On Windows Termalith starts its built-in
yserver; if the message says it could not start (it needs Windows 11 and a
Vulkan 1.3 graphics driver, which some virtual machines lack; the message
quotes the X server's own reason, e.g. "No Vulkan driver"), install VcXsrv,
which Termalith then starts instead. Tick *Forward X11* in the
session, and make sure the server allows it (`X11Forwarding yes` in
`sshd_config`) and has `xauth` installed.

## Serial consoles

**The port is not in the list.** Plug the adapter in and click **⟳** next to
*Port*, or type the name yourself (`COM3`, `/dev/ttyUSB0`,
`/dev/cu.usbserial-…`). If the system does not show it either, install the
driver for the adapter's chip (FTDI, Prolific, CH340, CP210x). Windows lists
it in Device Manager under *Ports (COM & LPT)*.

**"permission denied" on Linux.** Add yourself to the `dialout` group
(`sudo usermod -aG dialout $USER`), log out and log in again. Some
distributions use the group `uucp` instead.

**"permission denied … (is another program using the port?)" on Windows, or
"was not found or is not available".** Only one program can use a serial
port. Close the other terminal program, or the other Termalith tab, that has
it open. Otherwise the adapter was unplugged or got another name.

**Garbled text.** The speed is wrong. Try 9600 first, then 115200 (common on
newer devices), 38400 and 19200. If only some characters are wrong, check
data bits and parity (usually 8, *None*, 1 stop bit).

**Nothing appears.** Press <kbd>Enter</kbd> a few times: many devices stay
silent until then. Check that it is a console cable (rollover, or the
device's own USB console port) in the *console* port, that the device is on,
and that you chose the right port. Then set **Flow control** to *None*.

**You see output but cannot type, or "the serial line does not accept data
(check flow control)".** Set **Flow control** to *None*: *Hardware (RTS/CTS)*
waits for a signal that many console cables do not carry. With *Software
(XON/XOFF)*, <kbd>Ctrl</kbd>+<kbd>Q</kbd> resumes output that
<kbd>Ctrl</kbd>+<kbd>S</kbd> stopped.

**The console stopped after the adapter was unplugged or the computer
slept.** Right-click the tab and choose **Reconnect**.

## Finding logs and data

Sessions, settings and host keys, crash reports and session logs are in
different folders on each system: see
[Where your data is](passwords-and-data.md#where-your-data-is). To back up,
restore or move them, see
[Backup and moving to another computer](passwords-and-data.md#backup-and-moving-to-another-computer).

## Crashes

**Termalith closed unexpectedly.** The next start shows the saved crash
report (version, system, where the error happened; no passwords or terminal
contents). Nothing is sent automatically. Use **Copy report**, check it,
then **Report on GitHub** and paste it into the issue. Reports are kept in
the crash folder ([Where your data is](passwords-and-data.md#where-your-data-is),
at most 20) until you dismiss them. If the window itself hits an error, a
recovery screen offers **Reload**.

## Diagnostic report

**About → Diagnostic report…** collects what helps with a bug report: the
Termalith version and system, whether the password store, master password
and SSH agent are in use, your settings (on/off and numbers only), how many
sessions of each type you have, and the newest error reports. It never
includes session names, host names or user names, and it removes passwords,
private keys, tokens, IP addresses, `user@host` and e-mail addresses, host
names and your home folder from the error texts. Read it in the window, then
**Copy** it or **Save to file** (in the logs folder). Nothing is sent
automatically.

Still stuck? [Open an issue](https://github.com/mehaskari/Termalith/issues)
with your system, Termalith version (in About), what you tried and, if you
like, the diagnostic report.
