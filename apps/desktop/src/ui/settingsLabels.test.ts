/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";
import { SECTIONS } from "./SettingsDialog";
import dialog from "./SettingsDialog.tsx?raw";

const sources = import.meta.glob<string>(["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../dev/**", "!../generated/**"], {
  query: "?raw",
  import: "default",
  eager: true,
});

describe("messages that point to a setting", () => {
  it("name the section and the label the Settings dialog shows", () => {
    const labels = new Set([...dialog.matchAll(/label="([^"]+)"/g)].map((m) => m[1]));
    let seen = 0;
    for (const [file, text] of Object.entries(sources)) {
      for (const m of text.matchAll(/(?<!System )Settings → ([\w ]+?)(?: → “([^”]+)”|[.)<])/g)) {
        seen++;
        expect(SECTIONS.map((x) => x.label), `${file}: ${m[0]}`).toContain(m[1]);
        if (m[2]) expect([...labels], `${file}: ${m[0]}`).toContain(m[2]);
      }
      // Every mention has the form checked above.
      expect(text.match(/(?<!System )Settings → (?![\w ]+?(?: → “[^”]+”|[.)<]))/g), file).toBeNull();
    }
    expect(seen).toBeGreaterThan(3);
  });
});
