---
description: What you can rely on from Termalith 1.0 — your database, settings, exported and shared session files and command-line switches keep working; what may change, and what is still experimental.
---

# What stays compatible

From version 1.0 on, Termalith's version number tells you what an update may
change. Everything on this page keeps working in every 1.x version; breaking
one of these promises needs a version 2.0.

## Your data

Sessions, folders, tags, favorites, snippets, macros, shared credentials,
trusted certificates, transfer history and settings are in one database,
`termalith.db` in the
[data folder](guide/passwords-and-data.md#where-your-data-is).

- **A newer version takes over your data by itself**, from version 0.5.0 on.
  Before it changes the layout of the database, it puts a copy of the old one
  next to it (`termalith.db.v<N>.bak`; the newest three are kept).
- **There is no way back with the same file.** Once a newer version has
  changed the layout, an older one refuses to open the database, says so and
  leaves it as it is. To go back, use the copy:
  [After an update](guide/passwords-and-data.md#backup-and-moving-to-another-computer).
  What you changed since the update is not in it.
- **Settings:** new ones start with their default. If a stored setting has a
  value your version does not know, only that setting goes back to its
  default. Two are handled more strictly: a proxy that cannot be read stops
  the connections that would use it (instead of connecting around it) until
  you choose one again, and an unreadable idle lock still locks.

## Exported and shared session files

**Export sessions…**, **Export folder…** and
[shared session files](guide/sessions.md#shared-session-files-team) use the
same JSON format. Each file carries its format version, currently 1; it is
not the version of the app.

- **Older files can always be read**, from version 0.5.0 on. What an old file
  does not mention gets its default.
- **Files from a newer Termalith** work as long as their format version is
  the same. Details your version does not know are ignored. A session type or
  kind of login it does not know refuses the file, and the message names the
  session. A higher format version is refused as a whole: update Termalith.
- **An import takes all of a file or nothing.** Only sessions you already
  have, and S3 sessions without an access key, are skipped.
- **A shared file that cannot be read keeps the last list.** If only some of
  its sessions cannot be used, the others are updated, those stay as they
  were, and **Settings → Shared sessions** says which and why.

The file names a private key by its path. A path from another system (Windows
or macOS and Linux) is taken over as it is; when you connect, Termalith asks
you to choose the key on this computer in the session.

## Command-line switches

`--session` (`-s`), `--folder`, `--connect`, `--local` and addresses such as
`ssh://me@host` keep their meaning
([Open from a shortcut or a script](guide/sessions.md#open-from-a-shortcut-or-a-script)).
Unknown switches are ignored.

## What may change in any version

- How the app looks, its texts, menus and keyboard shortcuts.
- The inner layout of the database and of the other files in the data folder.
  Read your sessions from an export, not from the database.
- The text of session logs, crash reports and the diagnostic report.
- What can be imported from other programs, whose formats are not ours.
- The systems Termalith runs on, when their makers no longer support them;
  the [changelog](changelog.md) says so.

## Still experimental

**RDP and VNC inside Termalith**
([Settings → Connections](guide/settings.md#connections), off by default)
may still change in any version. The sessions themselves are covered: they
stay in your list and open in your installed client.
