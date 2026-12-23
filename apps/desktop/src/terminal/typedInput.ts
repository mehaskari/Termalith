import type { IDisposable, Terminal } from "@xterm/xterm";

/** The part of xterm's core that tells input from replies (xterm is pinned; the test catches a change). */
interface XtermCore {
  _core?: { coreService?: { onUserInput?: (listener: () => void) => IDisposable } };
}

/** A mouse report, always sent whole. The older encoding does not come through `onData`. */
const MOUSE_REPORT = /^\x1b\[<\d+;\d+;\d+[Mm]$/;

/** Scrolling in a full-screen program and Alt+click send arrow keys meant for this screen only. */
const byMouse = () => {
  const type = (globalThis as { event?: Event }).event?.type;
  return type === "wheel" || type === "mouseup";
};

/**
 * Everything `term` sends. `typed` is true for what the user typed or pasted,
 * and false for what belongs to this terminal's own server: xterm's answers
 * to its queries, and focus and mouse reports.
 *
 * `onData` alone cannot tell them apart, and their text does not either (F3
 * with a modifier looks like a cursor position report), so this uses what
 * xterm knows: its core announces user input right before the data. Without
 * that announcement nothing counts as typed.
 */
export function onTerminalData(term: Terminal, listener: (data: string, typed: boolean) => void): IDisposable {
  let announced = false;
  const user = (term as unknown as XtermCore)._core?.coreService?.onUserInput?.(() => {
    announced = true;
  });
  const data = term.onData((text) => {
    const typed = announced && !MOUSE_REPORT.test(text) && !byMouse();
    announced = false;
    listener(text, typed);
  });
  return {
    dispose: () => {
      user?.dispose();
      data.dispose();
    },
  };
}
