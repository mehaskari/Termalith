import { describe, expect, it } from "vitest";
import { Terminal } from "@xterm/xterm";
import { OutputHighlighter, findKeywords, keywordPattern } from "./highlight";

describe("findKeywords", () => {
  it("finds kinds regardless of case", () => {
    expect(findKeywords("Connection refused: ERROR")).toEqual([
      { start: 11, length: 7, kind: "bad" },
      { start: 20, length: 5, kind: "bad" },
    ]);
    expect(findKeywords("warning: disk")[0]?.kind).toBe("warn");
    expect(findKeywords("tests passed, ok")).toMatchObject([{ kind: "good" }, { kind: "good" }]);
  });

  it("matches whole words only", () => {
    expect(findKeywords("terrors bookkeeping okay failing")).toEqual([]);
    expect(findKeywords("")).toEqual([]);
  });
});

describe("extra keywords", () => {
  const pattern = keywordPattern({ bad: ["err-disabled", "down", "a+b"], good: ["up"] });

  it("colors the user's words whole, on top of the built-in ones", () => {
    const hits = findKeywords("Gi0/1 is down, Gi0/2 err-disabled, Gi0/3 up; error", pattern);
    expect(hits.map((h) => h.kind)).toEqual(["bad", "bad", "good", "bad"]);
    expect(findKeywords("update shutdown-x downtime", pattern)).toEqual([]);
    expect(findKeywords("DOWN", pattern)[0]?.kind).toBe("bad");
    expect(findKeywords("x a+b y", pattern)[0]?.length).toBe(3);
  });

  it("keeps the built-in words without extras", () => {
    expect(findKeywords("build failed, 2 warnings").map((h) => h.kind)).toEqual(["bad", "warn"]);
  });
});

describe("coloring while output arrives", () => {
  const start = () => {
    const term = new Terminal({ cols: 40, rows: 5, scrollback: 20, allowProposedApi: true });
    const colored: number[] = [];
    const register = term.registerDecoration.bind(term);
    term.registerDecoration = (o) => {
      colored.push(o.marker.line);
      return register(o);
    };
    const highlighter = new OutputHighlighter(term);
    highlighter.setEnabled(true);
    const print = (text: string) =>
      new Promise<void>((done) =>
        term.write(text, () => {
          highlighter.schedule();
          done();
        }),
      );
    return { colored, highlighter, print };
  };
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

  it("goes on once the scrollback is full", async () => {
    const { colored, highlighter, print } = start();
    await print("plain\r\n".repeat(100));
    await wait(200);
    expect(colored).toEqual([]);
    await print("error\r\n".repeat(3));
    await wait(200);
    expect(colored).toHaveLength(3);
    // Nothing is colored twice.
    await print("plain\r\n");
    await wait(200);
    expect(colored).toHaveLength(3);
    highlighter.dispose();
  });

  it("does not color the scrollback again after the screen was cleared or redrawn", async () => {
    const { colored, highlighter, print } = start();
    await print("error\r\n".repeat(12));
    await wait(200);
    expect(colored).toHaveLength(12);
    await print("\x1b[H\x1b[2Jplain\r\n");
    await wait(200);
    expect(colored).toHaveLength(12);
    await print("error\r\n");
    await wait(200);
    expect(colored).toHaveLength(13);
    // A program that goes up and draws its lines anew.
    await print("\x1b[H\x1b[Jplain\r\nerror\r\n");
    await wait(200);
    expect(colored).toHaveLength(14);
    highlighter.dispose();
  });

  it("does not wait for output that never pauses, also after being turned off and on", async () => {
    const { colored, highlighter, print } = start();
    await print("plain\r\n");
    highlighter.setEnabled(false);
    await wait(600);
    highlighter.setEnabled(true);
    for (let i = 0; i < 20; i++) {
      await print("error\r\n");
      await wait(50);
    }
    expect(colored.length).toBeGreaterThan(5);
    highlighter.dispose();
  });
});
