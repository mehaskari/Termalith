import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { bufferLines } from "./TerminalView";

describe("terminal output as text", () => {
  it("keeps lines whole that only wrapped at the terminal's width", async () => {
    const term = new Terminal({ cols: 10, rows: 5, allowProposedApi: true });
    await new Promise<void>((done) => term.write("$ cat f\r\n12345678  abcdefghijKLM\r\n1234567890\r\nend\r\n", done));
    expect(bufferLines(term)).toEqual(["$ cat f", "12345678  abcdefghijKLM", "1234567890", "end"]);
    term.dispose();
  });
});
