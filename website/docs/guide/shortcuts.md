---
description: Termalith keyboard shortcuts for macOS, Windows and Linux, and how to use the session list, tabs and Files panel with the keyboard only.
---

# Keyboard shortcuts

On Windows and Linux Termalith uses <kbd>Ctrl</kbd>+<kbd>Shift</kbd> where
macOS uses <kbd>Cmd</kbd>, so programs in the terminal keep their
<kbd>Ctrl</kbd> keys (<kbd>Ctrl</kbd>+<kbd>C</kbd> still interrupts).

| Action | macOS | Windows / Linux |
|---|---|---|
| Command palette | <kbd>Cmd</kbd>+<kbd>K</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> |
| New local terminal | <kbd>Cmd</kbd>+<kbd>T</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> |
| Close tab | <kbd>Cmd</kbd>+<kbd>W</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>W</kbd> |
| Next / previous tab | <kbd>Ctrl</kbd>+<kbd>Tab</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Tab</kbd> | same |
| Go to tab 1–8 (9: the last tab) | <kbd>Cmd</kbd>+<kbd>1</kbd>…<kbd>9</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>1</kbd>…<kbd>9</kbd> |
| Find in terminal | <kbd>Cmd</kbd>+<kbd>F</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> |
| Copy / paste | <kbd>Cmd</kbd>+<kbd>C</kbd> / <kbd>V</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> / <kbd>V</kbd> |
| Font size bigger / smaller / reset | <kbd>Cmd</kbd>+<kbd>+</kbd> / <kbd>-</kbd> / <kbd>0</kbd> | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>+</kbd> / <kbd>-</kbd> / <kbd>0</kbd> |
| Save a file in the editor | <kbd>Cmd</kbd>+<kbd>S</kbd> | <kbd>Ctrl</kbd>+<kbd>S</kbd> |

## Keyboard-only use

**Session list:** <kbd>↑</kbd> <kbd>↓</kbd> move between rows,
<kbd>→</kbd> opens a folder (or steps into it), <kbd>←</kbd> closes it (or
goes to the folder above), <kbd>Home</kbd> / <kbd>End</kbd> jump to the first
or last row, <kbd>Enter</kbd> connects, and <kbd>Shift</kbd>+<kbd>F10</kbd>
(or the context-menu key) opens the row's actions, where the arrow keys and
<kbd>Esc</kbd> work. Rows have descriptive labels for screen readers. With
the mouse, <kbd>Cmd</kbd>/<kbd>Ctrl</kbd>+click and <kbd>Shift</kbd>+click
[select several sessions](sessions.md#create-edit-connect);
<kbd>Esc</kbd> in the list clears the selection.

**Terminal:** <kbd>Shift</kbd>+right-click opens the terminal's menu when
*Right-click pastes* is on. In the find bar, <kbd>Enter</kbd> goes to the
next match, <kbd>Shift</kbd>+<kbd>Enter</kbd> to the previous one and
<kbd>Esc</kbd> closes it.

**Tab bar:** <kbd>←</kbd> <kbd>→</kbd> switch tabs, <kbd>Enter</kbd> moves
into the tab (the terminal or file list), <kbd>Delete</kbd> closes it,
<kbd>F2</kbd> renames it and <kbd>Shift</kbd>+<kbd>F10</kbd> opens its menu.

**Files panel:** <kbd>↑</kbd> <kbd>↓</kbd> move between files;
<kbd>Alt</kbd>+<kbd>↑</kbd> or <kbd>Backspace</kbd> opens the parent folder.

## High contrast

When the system asks for more contrast (macOS: *System Settings →
Accessibility → Display → Increase contrast*; Windows: a contrast theme),
Termalith draws stronger lines and text and thicker focus rings, and the
connection lights differ by shape as well as color: a filled dot is
connected, a ring is connecting, a square is dropped. Windows contrast
themes also recolor switches and selected items with the system's colors.

