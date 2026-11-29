// Unix permission bits for the file browser (SFTP): display and editing.

/** `rwxr-xr-x` for the low 12 bits; setuid/setgid/sticky as s/S and t/T. */
export function modeString(mode: number): string {
  const m = mode & 0o7777;
  const triad = (bits: number, special: boolean, specialChar: string) => {
    const r = bits & 4 ? "r" : "-";
    const w = bits & 2 ? "w" : "-";
    const x = bits & 1;
    const last = special ? (x ? specialChar : specialChar.toUpperCase()) : x ? "x" : "-";
    return r + w + last;
  };
  return (
    triad((m >> 6) & 7, !!(m & 0o4000), "s") + triad((m >> 3) & 7, !!(m & 0o2000), "s") + triad(m & 7, !!(m & 0o1000), "t")
  );
}

/** Octal digits: three, or four when setuid/setgid/sticky are set. */
export function modeOctal(mode: number): string {
  const m = mode & 0o7777;
  return m > 0o777 ? m.toString(8).padStart(4, "0") : m.toString(8).padStart(3, "0");
}

/** "755" or "0644" → bits; null when it is not 3 or 4 octal digits. */
export function parseOctal(text: string): number | null {
  const t = text.trim();
  if (!/^[0-7]{3,4}$/.test(t)) return null;
  return parseInt(t, 8);
}

export const WHO = [
  ["Owner", 6],
  ["Group", 3],
  ["Others", 0],
] as const;
export const WHAT = [
  ["Read", 4],
  ["Write", 2],
  ["Run", 1],
] as const;
