/**
 * Links in terminal output. The output is untrusted: an OSC 8 link can show
 * one address and lead to another, so the real one is shown before it opens
 * and only http and https are ever opened.
 */
export interface WebLink {
  /** The address that opens, as the browser reads it (international names as punycode). */
  href: string;
  /** Where it really leads, without a "user@" part made to look like a host. */
  host: string;
}

/** `uri` as a web link, or null for anything but http and https. */
export function webLink(uri: string): WebLink | null {
  try {
    const url = new URL(uri);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return { href: url.href, host: url.host };
  } catch {
    return null;
  }
}

/** A click opens a link only with Cmd or Ctrl held; `open` gets the shown address. */
export function followLink(
  event: Pick<MouseEvent, "metaKey" | "ctrlKey">,
  uri: string,
  open: (href: string) => void,
): void {
  if (!event.metaKey && !event.ctrlKey) return;
  const link = webLink(uri);
  if (link) open(link.href);
}
