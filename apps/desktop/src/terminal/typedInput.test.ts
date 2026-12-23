import { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, it, vi } from "vitest";
import { onTerminalData } from "./typedInput";

/** xterm's own services, to send what needs a screen (paste, composition, mouse, focus). */
interface Core {
  _core: {
    coreService: { triggerDataEvent: (data: string, wasUserInput?: boolean) => void };
    coreMouseService: { triggerMouseEvent: (e: object) => boolean };
  };
}

const start = () => {
  const term = new Terminal({ allowProposedApi: true });
  const sent: string[] = [];
  const typed: string[] = [];
  const sub = onTerminalData(term, (data, byUser) => {
    sent.push(data);
    if (byUser) typed.push(data);
  });
  const core = (term as unknown as Core)._core;
  const receive = (data: string) => new Promise<void>((done) => term.write(data, done));
  return { term, sent, typed, sub, core, receive };
};

const event = (type: string) => vi.stubGlobal("event", { type });

describe("typed input", () => {
  afterEach(() => vi.unstubAllGlobals());

  it.each([
    ["device attributes", "\x1b[c", "\x1b[?1;2c"],
    ["secondary device attributes", "\x1b[>c", "\x1b[>0;276;0c"],
    ["status", "\x1b[5n", "\x1b[0n"],
    ["cursor position", "\x1b[6n", "\x1b[1;1R"],
    ["private cursor position", "\x1b[?6n", "\x1b[?1;1R"],
    ["mode", "\x1b[?2004$p", "\x1b[?2004;2$y"],
    ["setting", "\x1bP$qr\x1b\\", "\x1bP1$r1;24r\x1b\\"],
  ])("leaves out the answer to a query: %s", async (_name, query, answer) => {
    const { sent, typed, receive } = start();
    await receive(query);
    expect(sent).toEqual([answer]);
    expect(typed).toEqual([]);
  });

  it("keeps every key, also right after an answer", async () => {
    const { term, sent, typed, receive } = start();
    // Shift+F3 (the last one) reads like a cursor position report.
    const keys = ["a", "\r", "\x03", "\x1b[A", "\x1bOA", "\x1b[15~", "\x1bb", "é", "日本", "\x1b[1;2R"];
    for (const key of keys) {
      await receive("\x1b[6n");
      term.input(key);
    }
    expect(typed).toEqual(keys);
    expect(sent).toHaveLength(2 * keys.length);
  });

  it("keeps a bracketed paste whole", async () => {
    const { typed, core, receive } = start();
    await receive("\x1b[?2004h\x1b[c");
    event("click"); // the "Paste this?" dialog
    core.coreService.triggerDataEvent("\x1b[200~ls\r\x1b[201~", true);
    expect(typed).toEqual(["\x1b[200~ls\r\x1b[201~"]);
  });

  it.each(["1006", "1016"])("leaves out focus and mouse reports (mouse mode %s)", async (encoding) => {
    const { term, sent, typed, core, receive } = start();
    await receive(`\x1b[?1000h\x1b[?${encoding}h`);
    const at = { col: 1, row: 2, x: 9, y: 30, button: 0, ctrl: false, alt: false, shift: false };
    core.coreMouseService.triggerMouseEvent({ ...at, action: 1 });
    core.coreMouseService.triggerMouseEvent({ ...at, action: 0 });
    core.coreService.triggerDataEvent("\x1b[I");
    expect(sent).toHaveLength(3);
    expect(typed).toEqual([]);
    term.input("x");
    expect(typed).toEqual(["x"]);
  });

  it("leaves out arrow keys that stand for the wheel or Alt+click", () => {
    const { term, sent, typed } = start();
    for (const type of ["wheel", "mouseup", "keydown"]) {
      event(type);
      term.input("\x1b[A");
    }
    expect(sent).toHaveLength(3);
    expect(typed).toHaveLength(1);
  });

  it("stops with its subscription", () => {
    const { term, sent, sub } = start();
    sub.dispose();
    term.input("x");
    expect(sent).toEqual([]);
  });
});
