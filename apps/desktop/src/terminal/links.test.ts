import { describe, expect, it } from "vitest";
import { followLink, webLink } from "./links";

describe("links in terminal output", () => {
  it("accepts only http and https", () => {
    expect(webLink("https://example.com/a?b=1")).toEqual({ href: "https://example.com/a?b=1", host: "example.com" });
    expect(webLink("http://10.0.0.1:8080")?.host).toBe("10.0.0.1:8080");
    for (const bad of ["javascript:alert(1)", "file:///etc/passwd", "ssh://host", "data:text/html,x", "example.com", ""])
      expect(webLink(bad)).toBeNull();
  });

  it("names the real host of a disguised address", () => {
    expect(webLink("https://bank.example@evil.test/login")?.host).toBe("evil.test");
    // A Cyrillic letter that looks like a Latin one.
    expect(webLink("https://\u0430pple.com/")?.host).toMatch(/^xn--/);
  });

  it("opens only with Cmd or Ctrl held, and the address that was shown", () => {
    const opened: string[] = [];
    const open = (href: string) => opened.push(href);
    followLink({ metaKey: false, ctrlKey: false }, "https://example.com", open);
    expect(opened).toEqual([]);
    followLink({ metaKey: true, ctrlKey: false }, "https://example.com", open);
    followLink({ metaKey: false, ctrlKey: true }, "HTTPS://Example.com/x", open);
    followLink({ metaKey: true, ctrlKey: true }, "file:///etc/passwd", open);
    expect(opened).toEqual(["https://example.com/", "https://example.com/x"]);
  });
});
