---
description: Working in Termalith terminals — local shells, tabs, split panes, broadcast typing, snippets with variables, macros, session logs, find, keyword colors and per-session looks.
---

# Terminals

## Local terminals and shells

**Local** in the rail on the left (or **+** in the tab bar) opens a
terminal on your computer; right-click **Local** to pick a shell (zsh, bash, fish…; on Windows PowerShell, cmd,
Git Bash and WSL distributions). Set the default in [Settings](settings.md)
→ *Shell for new local terminals*.

On Windows, PowerShell and cmd have no `ls` or `grep`. Turn on *Settings →
Terminal → Unix commands in PowerShell and cmd*: Termalith's local terminals
then have about 75 Unix commands from the Microsoft Coreutils included in
the installer (or an installed Microsoft Coreutils, Git for Windows or
MSYS2), without changes to the system PATH.

## Tabs

Every connection opens in a tab. Right-click a tab (or press
<kbd>Shift</kbd>+<kbd>F10</kbd>) to **reconnect**, **rename**,
**duplicate** (local and SSH), **save its output** or close other tabs.
**Reconnect** closes the connection and opens it again, also when it still
looks connected but hangs (SSH, Telnet, Mosh, serial and file browser tabs).
The open side panel and split panes [come back](ssh.md#reconnect).
<kbd>Cmd</kbd>+<kbd>K</kbd> (macOS) or
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> (Windows, Linux) opens the
**command palette**, which searches tabs, sessions and actions. All
shortcuts: [Keyboard shortcuts](shortcuts.md).

A small dot after a tab's title means new output arrived while you were in
another tab, e.g. a long command finished. It goes away when you open the tab.

### Move a tab to its own window

Right-click a terminal tab and choose **Move to new window** to put it on
another screen. The shell or connection keeps running: nothing reconnects,
and the new window starts with the text the tab showed (without its colors).
Find, copy and paste work there as in the main window. Closing that window
closes the terminal; closing the main window closes all of them.

It works for local, SSH, Telnet and serial terminals without split panes
(close the extra panes first). The Files, Tunnels and Snippets panels stay
with the main window.

## Split panes

The first three toolbar buttons split the tab **side by side**, **top and
bottom**, or into **four panes**:

![Four panes in one tab](../assets/screenshots/four-panes.png)

SSH panes share the tab's connection, so splitting is instant and needs no
second login. A new local pane starts your system's default shell. Telnet
and serial tabs cannot be split, because the device has only one console.

## Broadcast typing

**Broadcast…** types into several terminals at once, e.g. to run
`sudo apt update && sudo apt upgrade -y` on five servers by typing it once.
Pick the target terminals (**Select all** ticks every one); the source shows
a red banner and every target is marked, so you always know where your
keystrokes go. Type in the terminal with the red *BROADCASTING* banner.
Everything you type or paste there goes to the targets; mouse clicks and
scrolling in programs such as `htop` or `less` stay in that terminal.

- **A whole folder at once:** right-click a folder in the sidebar →
  **Open all and type into them at once…** opens its SSH and Telnet
  sessions and asks which of them to type into, all ticked. Terminals that
  are still connecting are listed as *connecting…* and receive what you type
  once they are connected.
- **Side by side:** tick **Show the terminals side by side** (on by default
  for a folder) to see the source and every target together, so you can
  watch each server's output. **Show as tabs** in the red banner switches
  back, **Show side by side** switches again.
- **Stop broadcast** on the source ends it; it also ends when the source
  tab closes or its connection ends.

## Snippets

**Snippets** keeps commands you use often. A snippet can contain
`{{variables}}`; when you run it you fill them in and see exactly what will
be typed, and choose whether to press <kbd>Enter</kbd>.

![The Snippets panel](../assets/screenshots/snippets.png)

## Macros

**Macro** on the toolbar records what you type or paste, including the pauses. Stop it, check the
recorded keys and give it a name; **▶** under *Macros* in the Snippets panel
plays it in the current terminal. Recording captures everything, passwords
included, and macros are stored unencrypted, so discard a recording if you
typed a password.

**✎** next to a macro edits it: rename it, change how long each step waits
(seconds, up to 10 minutes) and what it types, delete steps or add new
ones. **Wait for** makes a step wait until the terminal shows a text, such
as the prompt `#` or `Password:`, before typing; if it does not appear
within 60 seconds the macro stops and says so. **■** stops a macro, also
while it waits. Keys are written
as text: Enter is `\r`, Tab `\t`, Escape `\e`, a backslash `\\`.

## Logs and saved output

- **Log** saves everything the tab shows as plain text in
  `Documents/Termalith Logs`. [Settings](settings.md) can log every new
  terminal automatically. Logs may contain sensitive output.
- **Save output…** in the tab menu saves what is on screen plus the
  scrollback.

## Find, copy and links

- **Right-click in a terminal** for *Copy*, *Paste*, *Select all*,
  *Find…*, *Copy all output*, *Save output to file* and *Clear scrollback*.
  With *Right-click pastes* on in [Settings](settings.md), a right-click
  pastes and <kbd>Shift</kbd>+right-click opens the menu.

    ![The terminal's right-click menu](../assets/screenshots/terminal-menu.png)

- <kbd>Cmd</kbd>+<kbd>F</kbd> (macOS) or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd>
  finds text in the scrollback.
- Copy and paste: <kbd>Cmd</kbd>+<kbd>C</kbd>/<kbd>V</kbd> (macOS) or
  <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd>/<kbd>V</kbd>. Optional in
  [Settings](settings.md): copy on select, paste with a right-click.
- **Risky pastes are shown first.** Before pasting several lines (each runs
  as soon as it arrives), text ending in a line break, a download piped into
  a shell (`curl … | sh`), or invisible or control characters, Termalith
  shows the text and why it asks; **Paste** or **Cancel**. Invisible
  characters appear as `⟨U+200B⟩`. *Settings → Terminal → Warn before risky
  pastes* turns this off.
- Hold <kbd>Cmd</kbd> (macOS) or <kbd>Ctrl</kbd> and click a link to open it
  in your browser (`http` and `https` only). Pointing at a link shows the
  address it really leads to, which can differ from its text.

## Colors, fonts and keyword colors

- [Settings](settings.md) chooses the terminal colors (Solarized Dark and
  Light, Nord, Gruvbox Dark, Tomorrow Night, or following the app theme), font, font size, cursor and
  scrollback.
- *Color keywords in terminal output* shows words such as *error*,
  *warning* and *ok* in color. Add your own under *Red words*, *Yellow
  words* and *Green words*, for example `err-disabled, down` and `up` for
  switch port states. Words match whole, so `up` does not color `update`.
  The newest 1,000 colored words of a terminal are kept.
  Only the display changes: copied text and logs stay as they were, and
  full-screen programs are left alone.

## Per-session look

**Look: icon, colors and font** in the session dialog can give a session its
own colors, font size and font, so production servers stand out. Empty
fields follow Settings. Works for SSH, Telnet and serial sessions.
