// What the session editor says about RDP/VNC and X11, kept apart from the
// dialog so the wording follows the settings and the system it runs on.
import type { DesktopClient } from "../terminal/api";
import type { SessionFormState } from "./sessionList";

const INSTALL_HINT: Record<"rdp" | "vnc", string> = {
  rdp: "No RDP client is installed, so this session opens inside Termalith (no client needed). To use an external client, install Windows App (macOS) or FreeRDP (xfreerdp, Linux); Windows normally includes Remote Desktop Connection.",
  vnc: "No VNC client is installed, so this session opens inside Termalith (no client needed). To use an external client: Screen Sharing on macOS, TigerVNC or RealVNC Viewer on Windows, TigerVNC (vncviewer) on Linux.",
};

/**
 * Where an RDP or VNC session opens: inside Termalith when that setting is
 * on or no client is installed, else in the installed client.
 */
export function desktopHint(protocol: "rdp" | "vnc", client: DesktopClient | null, embedded: boolean): string {
  if (embedded)
    return "Opens in a tab inside Termalith (Settings → Connections). You are asked for the password when connecting, unless it is saved.";
  if (!client) return INSTALL_HINT[protocol];
  return `Opens in ${client.name} (external window).${
    client.asksPasswordFirst
      ? " You will be asked for the password when connecting; it is not saved."
      : " The client asks for credentials itself."
  } To open it inside Termalith, turn that on in Settings → Connections.`;
}

/**
 * Why a Telnet session cannot log in automatically: it has neither its own
 * user name nor a credential. Without this it would be saved with the option
 * silently off.
 */
export function autoLoginProblem(
  form: Pick<SessionFormState, "protocol" | "telnetLogin" | "username" | "credentialId">,
): string | null {
  const wanted = form.protocol === "telnet" && form.telnetLogin;
  return wanted && !form.username.trim() && !form.credentialId
    ? "Type a username or choose a credential for the automatic login."
    : null;
}

/** What X11 forwarding needs on this computer. */
export function x11Hint(system: "windows" | "mac" | "other"): string {
  const server = {
    windows: "Termalith starts an installed VcXsrv or Xming, or its built-in X server (needs Windows 11 and Vulkan 1.3), when none is running.",
    mac: "Needs an X server on this Mac: install XQuartz.",
    other: "Uses this computer's X server.",
  }[system];
  return `${server} Programs on the server can then open windows on your screen.`;
}

/** The system this window runs on, from the browser engine. */
export function currentSystem(platform = typeof navigator === "undefined" ? "" : navigator.platform || navigator.userAgent) {
  return /^Win|Windows/.test(platform) ? "windows" : /Mac/.test(platform) ? "mac" : "other";
}
