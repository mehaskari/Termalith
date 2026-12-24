// Typed wrappers around the IPC commands. The backend validates all
// arguments; nothing here is a security boundary.
import { Channel, type InvokeArgs, invoke as tauriInvoke } from "@tauri-apps/api/core";
// IPC types generated from the Rust definitions (ts-rs, R-005, ADR-039).
import type { ActivityEntry } from "../generated/ActivityEntry";
import type { Appearance } from "../generated/Appearance";
import type { Credential } from "../generated/Credential";
import type { AuthMethod } from "../generated/AuthMethod";
import type { Icon } from "../generated/Icon";
import type { S3Options } from "../generated/S3Options";
import type { ServerInfo } from "../generated/ServerInfo";
import type { ServerKind } from "../generated/ServerKind";
import type { ServerState } from "../generated/ServerState";
import type { SessionInput } from "../generated/SessionInput";
import type { SessionProtocol } from "../generated/SessionProtocol";
import type { SessionRecord } from "../generated/SessionRecord";
import type { Settings } from "../generated/Settings";
import type { TransferEvent } from "../generated/TransferEvent";
import type { TransferRecord } from "../generated/TransferRecord";

export type TerminalId = number;

export interface ExitPayload {
  exit: { code: number; signal: string | null } | null;
}

export interface IpcError {
  code: string;
  message: string;
  detail?: unknown;
}

export function isIpcError(e: unknown): e is IpcError {
  return (
    typeof e === "object" &&
    e !== null &&
    typeof (e as IpcError).code === "string" &&
    typeof (e as IpcError).message === "string"
  );
}

type BlockedListener = (e: IpcError) => void;
const localNetworkListeners = new Set<BlockedListener>();

/**
 * Called whenever a command fails because macOS (probably) blocks the local
 * network for Termalith. Returns an unsubscribe function.
 */
export function onLocalNetworkBlocked(listener: BlockedListener): () => void {
  localNetworkListeners.add(listener);
  return () => localNetworkListeners.delete(listener);
}

/** Every command goes through here so blocked connections are noticed in one place. */
async function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try {
    return await tauriInvoke<T>(cmd, args);
  } catch (e) {
    if (isIpcError(e) && e.code === "local_network_blocked") for (const l of localNetworkListeners) l(e);
    throw e;
  }
}

export const openLocalNetworkSettings = () => invoke<void>("open_local_network_settings");
export const restartApp = () => invoke<void>("app_restart");
/** Installed Unix tools that Windows terminals would get (null: none found). */
export const unixToolsStatus = () => invoke<{ name: string; dir: string } | null>("unix_tools_status");
/** The redacted diagnostic report (About → Diagnostic report). */
export const diagnosticsReport = () => invoke<string>("diagnostics_report");
/** Saves a fresh report to the logs folder; returns its path. */
export const diagnosticsSave = () => invoke<string>("diagnostics_save");
/** Whether closing the window or quitting should ask first (connections open). */
export const setQuitGuard = (ask: boolean) => invoke<void>("app_set_quit_guard", { ask });
/** Quits after the user agreed. */
export const quitApp = () => invoke<void>("app_quit");

/** Opens a terminal of the given size and wires its output/exit streams. */
export type Opener = (
  cols: number,
  rows: number,
  onOutput: (data: Uint8Array) => void,
  onExit: (payload: ExitPayload) => void,
) => Promise<TerminalId>;

function channels(onOutput: (data: Uint8Array) => void, onExit: (p: ExitPayload) => void) {
  const output = new Channel<ArrayBuffer>();
  output.onmessage = (buf) => onOutput(new Uint8Array(buf));
  const exit = new Channel<ExitPayload>();
  exit.onmessage = onExit;
  return { onOutput: output, onExit: exit };
}

/** A local shell; `shell` is an id from `listShells` (default: system shell). */
export const localTerminal =
  (shell?: string | null): Opener =>
  (cols, rows, onOutput, onExit) =>
    invoke<TerminalId>("terminal_open", { cols, rows, shell: shell ?? null, ...channels(onOutput, onExit) });

export const openLocalTerminal: Opener = localTerminal();

/** A saved Mosh session, run by the installed `mosh` client in a terminal. */
export const moshTerminal =
  (sessionId: string): Opener =>
  (cols, rows, onOutput, onExit) =>
    invoke<TerminalId>("mosh_open", { sessionId, cols, rows, ...channels(onOutput, onExit) });

export interface ShellChoice {
  id: string;
  name: string;
}

/** Installed shells, the system default first. */
export function listShells(): Promise<ShellChoice[]> {
  return invoke("terminal_shells");
}

/** Another terminal next to `source`: a local shell, or a shell on the same SSH connection. */
export const splitTerminal =
  (source: TerminalId): Opener =>
  (cols, rows, onOutput, onExit) =>
    invoke<TerminalId>("terminal_split", { source, cols, rows, ...channels(onOutput, onExit) });

export function writeTerminal(id: TerminalId, data: string): Promise<void> {
  return invoke("terminal_write", { id, data });
}

export function resizeTerminal(id: TerminalId, cols: number, rows: number): Promise<void> {
  return invoke("terminal_resize", { id, cols, rows });
}

export function ackTerminal(id: TerminalId, bytes: number): Promise<void> {
  return invoke("terminal_ack", { id, bytes });
}

export function closeTerminal(id: TerminalId): Promise<void> {
  return invoke("terminal_close", { id });
}

// ---------------------------------------------------------------- sessions

export type { AuthMethod, S3Options, SessionInput, SessionProtocol, SessionRecord };
/** A built-in picture (see ui/sessionIcons.tsx) and an optional #rrggbb color. */
export type SessionIcon = Icon;

export interface AppInfo {
  version: string;
  /** OS and architecture, e.g. "macos aarch64". */
  platform?: string;
  secretsAvailable: boolean;
  agentAvailable: boolean;
  /** Running from a portable folder: passwords are saved only with a master password. */
  portable?: boolean;
}

export interface ImportCandidate {
  alias: string;
  input: SessionInput;
  warnings: string[];
  jumpAlias: string | null;
}

export const sshConfigPreview = () => invoke<ImportCandidate[]>("ssh_config_preview");
export interface SshConfigReport {
  created: string[];
  skipped: string[];
  unresolvedJumps: string[];
  /** Entries left out, with the reason. */
  notImported: string[];
}
export const sshConfigImport = (aliases: string[]) => invoke<SshConfigReport>("ssh_config_import", { aliases });

export const appInfo = () => invoke<AppInfo>("app_info");

/** Whether a proxy password is saved; the password never reaches the UI. */
export const proxyPasswordStatus = () => invoke<boolean>("proxy_password_status");
/** Saves the proxy password in the OS credential store; null removes it. */
export const setProxyPassword = (password: string | null) => invoke<void>("proxy_password_set", { password });

export interface UpdateInfo {
  current: string;
  latest: string | null;
  newer: boolean;
  /** Release page on github.com. */
  url: string | null;
  prerelease: boolean;
}

/** Asks GitHub for the newest published release; never downloads anything. */
export const checkForUpdates = () => invoke<UpdateInfo>("update_check");

export interface MasterStatus {
  /** A master password is set. */
  protected: boolean;
  /** Saved passwords cannot be read until it is entered. */
  locked: boolean;
  /** Saved passwords that could not be encrypted with it at the last try. */
  unsealed: number;
}

export const masterStatus = () => invoke<MasterStatus>("master_status");
export const masterEnable = (password: string) => invoke<void>("master_enable", { password });
export const masterUnlock = (password: string) => invoke<void>("master_unlock", { password });
export const masterLock = () => invoke<void>("master_lock");
export const masterChange = (old: string, next: string) => invoke<void>("master_change", { old, new: next });
export const masterDisable = (password: string) => invoke<void>("master_disable", { password });
/** Forgotten master password: deletes every saved password. */
export const masterReset = () => invoke<void>("master_reset");

export interface ServerStats {
  cpuPercent: number | null;
  load1: number;
  memTotal: number;
  memUsed: number;
  diskTotal: number;
  diskUsed: number;
  rxPerSec: number | null;
  txPerSec: number | null;
}

/** `null` on servers the monitor cannot read (not Linux). */
export const serverStats = (id: TerminalId) => invoke<ServerStats | null>("server_stats", { id });
export const serverStatsStop = (id: TerminalId) => invoke<void>("server_stats_stop", { id });
export const listSessions = () => invoke<SessionRecord[]>("sessions_list");
export const createSession = (input: SessionInput) =>
  invoke<SessionRecord>("session_create", { input });
export const updateSession = (id: string, input: SessionInput) =>
  invoke<SessionRecord>("session_update", { id, input });
export const deleteSession = (id: string) => invoke<void>("session_delete", { id });
/** Puts sessions into `folder` in this order; no ids sorts the folder by name again. */
export const reorderSessions = (folder: string | null, ids: string[]) =>
  invoke<void>("sessions_reorder", { folder, ids });
export const forgetSessionSecret = (id: string) => invoke<void>("session_forget_secret", { id });

// ---------------------------------------------------------------- SSH

export interface QuickTarget {
  host: string;
  port: number;
  username: string;
  auth: AuthMethod;
}

export type SshTarget = { sessionId: string } | { quick: QuickTarget };

export type { Appearance };

export interface SshOpened {
  id: TerminalId;
  label: string;
  /** Why a password that should be saved was not. The login still worked. */
  saveError?: string | null;
}

export interface SshOpenRequest {
  sessionId?: string;
  quick?: QuickTarget;
  /** Sent once for this connection attempt; never stored in the UI. */
  password?: string;
  savePassword?: boolean;
  /** After a refusal for old algorithms: allow them once, or always for this session (ADR-043). */
  legacy?: "once" | "always";
  /** Saved SSH session: log in as this user (none saved, or "Connect as…"). */
  loginAs?: { username: string; remember: boolean };
}

export async function openSsh(
  request: SshOpenRequest,
  cols: number,
  rows: number,
  onOutput: (data: Uint8Array) => void,
  onExit: (payload: ExitPayload) => void,
): Promise<SshOpened> {
  return invoke("ssh_open", { request, cols, rows, ...channels(onOutput, onExit) });
}

export interface HostKeyPrompt {
  requestId: number;
  host: string;
  port: number;
  algorithm: string;
  fingerprint: string;
  /** RDP only: the certificate trusted before, when the server's changed. */
  previousFingerprint?: string;
}

/** Algorithm label the backend uses for RDP certificates. */
export const RDP_CERT_ALGORITHM = "RDP TLS certificate (SHA-256)";
export const FTPS_CERT_ALGORITHM = "FTPS TLS certificate (SHA-256)";

export type HostKeyAnswer = "reject" | "acceptOnce" | "acceptAndSave";

export const respondHostKey = (requestId: number, answer: HostKeyAnswer) =>
  invoke<boolean>("host_key_respond", { requestId, answer });

// ---------------------------------------------------------------- files

export interface RemoteEntry {
  name: string;
  kind: "dir" | "file" | "symlink" | "other";
  size: number | null;
  modified: number | null;
  permissions: number | null;
}

export type { TransferEvent };

export interface DroppedFile {
  token: number;
  name: string;
  /** Bytes; for a folder, the total of the files in it. */
  size: number;
  folder: boolean;
}

export const sftpHome = (terminalId: TerminalId) => invoke<string>("sftp_home", { terminalId });
/** Browse files as root through sudo; rejects with `password_required` when sudo needs one. */
export const sftpSudoStart = (terminalId: TerminalId, password: string | null) =>
  invoke<void>("sftp_sudo_start", { terminalId, password });
export const sftpSudoStop = (terminalId: TerminalId) => invoke<void>("sftp_sudo_stop", { terminalId });
export const sftpList = (terminalId: TerminalId, path: string) =>
  invoke<RemoteEntry[]>("sftp_list", { terminalId, path });

function transferChannel(onEvent: (e: TransferEvent) => void) {
  const ch = new Channel<TransferEvent>();
  ch.onmessage = onEvent;
  return ch;
}

export const sftpDownload = (
  terminalId: TerminalId,
  dir: string,
  name: string,
  size: number | null,
  onEvent: (e: TransferEvent) => void,
  connection?: string,
  folder = false,
) =>
  invoke<{ id: number; downloadsDir: string }>("sftp_download", {
    terminalId,
    dir,
    name,
    size,
    connection: connection ?? null,
    folder,
    onEvent: transferChannel(onEvent),
  });

export const sftpUpload = (
  terminalId: TerminalId,
  token: number,
  dir: string,
  onEvent: (e: TransferEvent) => void,
  connection?: string,
) => invoke<number>("sftp_upload", { terminalId, token, dir, connection: connection ?? null, onEvent: transferChannel(onEvent) });

export const cancelTransfer = (id: number) => invoke<boolean>("transfer_cancel", { id });
/** Pauses a running transfer; `retryTransfer` continues where it stopped. */
export const pauseTransfer = (id: number) => invoke<boolean>("transfer_pause", { id });

/** Runs a failed or cancelled transfer again; resolves to the new id. */
export const retryTransfer = (id: number, onEvent: (e: TransferEvent) => void) =>
  invoke<number>("transfer_retry", { id, onEvent: transferChannel(onEvent) });

export const forgetHostKey = (host: string, port: number) =>
  invoke<{ removed: number; remainingInUserFile: number }>("known_host_forget", { host, port });

// ---------------------------------------------------------------- tunnels

export type TunnelKind =
  | { kind: "local"; remoteHost: string; remotePort: number }
  | { kind: "socks" }
  | { kind: "remote"; targetHost: string; targetPort: number };

export type TunnelSpec = TunnelKind & { localPort: number; allowRemoteClients: boolean };

export type TunnelInfo = TunnelKind & {
  id: number;
  terminalId: number;
  localAddress: string;
  exposed: boolean;
  activeConnections: number;
  totalConnections: number;
};

export const startTunnel = (terminalId: TerminalId, spec: TunnelSpec) =>
  invoke<TunnelInfo>("tunnel_start", { terminalId, spec });
export const listTunnels = (terminalId: TerminalId) => invoke<TunnelInfo[]>("tunnel_list", { terminalId });
export const stopTunnel = (id: number) => invoke<boolean>("tunnel_stop", { id });

// ---------------------------------------------------------------- settings

/** App settings (generated from the Rust type, R-005). */
export type { Settings };

export const DEFAULT_SETTINGS: Settings = {
  theme: "system",
  fontSize: 13,
  fontFamily: "",
  cursorStyle: "block",
  cursorBlink: true,
  scrollback: 5000,
  logSessions: false,
  defaultShell: null,
  copyOnSelect: false,
  rightClickPaste: false,
  pasteWarning: true,
  autoReconnect: true,
  terminalScheme: "app",
  proxy: null,
  updateCheck: true,
  embeddedRdp: false,
  serverMonitor: false,
  highlightOutput: false,
  autoLockMinutes: 0,
  highlightBad: [],
  highlightWarn: [],
  highlightGood: [],
  lineHeight: 100,
  confirmClose: false,
  unixTools: false,
  sshKeepaliveSeconds: 30,
  maxTransfers: 3,
};

export const getSettings = () => invoke<Settings>("settings_get");
export const saveSettings = (settings: Settings) => invoke<void>("settings_save", { settings });
export const setFavorite = (id: string, favorite: boolean) => invoke<void>("session_set_favorite", { id, favorite });

// ---------------------------------------------------------------- folders

/** Folders stored on their own; others exist only through their sessions. */
export const listFolders = () => invoke<string[]>("folders_list");

/** A shared (team) session file. */
export interface SharedSource {
  id: string;
  label: string;
  location: string;
  syncedAt: number | null;
  lastError: string | null;
  sessions: number;
  /** The user's answer about `sensitive`; null: not asked yet. */
  allowed: boolean | null;
  /** How many sessions in the file use settings that need the user's yes. */
  sensitive: { commands: number; agent: number; x11: number; legacy: number };
}
export const listSharedSources = () => invoke<SharedSource[]>("shared_sources_list");
export const addSharedUrl = (label: string, url: string) => invoke<string>("shared_source_add_url", { label, url });
/** Opens the system file dialog; null when cancelled. */
export const addSharedFile = (label: string) => invoke<string | null>("shared_source_add_file", { label });
/** "Yes" takes effect with the next syncShared, "no" at once. */
export const allowSharedSource = (id: string, allow: boolean) => invoke<void>("shared_source_allow", { id, allow });
export const removeSharedSource = (id: string) => invoke<void>("shared_source_remove", { id });
export const syncShared = () =>
  invoke<Array<{ label: string; sessions: number | null; error: string | null }>>("shared_sync");

/** What the command line asked to open at startup (handed out once). */
export type LaunchRequest =
  | { kind: "session"; name: string }
  | { kind: "folder"; path: string }
  | { kind: "connect"; text: string }
  | { kind: "local" };
export const launchRequests = () => invoke<LaunchRequest[]>("launch_requests");
/** Folders that have an icon, as [path, icon]. */
export const listFolderIcons = () => invoke<Array<[string, SessionIcon]>>("folder_icons_list");
export const setFolderIcon = (path: string, icon: SessionIcon | null) => invoke<void>("folder_icon_set", { path, icon });
/** Returns the normalized path ("A / B" becomes "A/B"). */
export const createFolder = (path: string) => invoke<string>("folder_create", { path });
/** Renames or moves a folder with its subfolders and sessions. */
export const renameFolder = (from: string, to: string) => invoke<string>("folder_rename", { from, to });
/** Refused while sessions are inside. */
export const deleteFolder = (path: string) => invoke<void>("folder_delete", { path });
export const moveSession = (id: string, folder: string | null) => invoke<void>("session_move", { id, folder });
/** Exports all sessions, or one folder with its subfolders. */
export const exportSessions = (folder?: string) =>
  invoke<{ json: string; savedTo: string | null }>("sessions_export", { folder: folder ?? null });
/** Accepts a Termalith export or a MobaXterm `.mxtsessions` file. */
export const importSessions = (text: string) =>
  invoke<{ created: string[]; skipped: string[]; unresolvedJumps: string[]; notImported: string[] }>(
    "sessions_import",
    { json: text },
  );

// ---------------------------------------------------------------- serial

export interface SerialConfig {
  path: string;
  baudRate: number;
  dataBits: number;
  parity: "none" | "odd" | "even";
  stopBits: number;
  flowControl: "none" | "software" | "hardware";
}

export interface SerialPortInfo {
  path: string;
  description: string;
}

export const serialPorts = () => invoke<SerialPortInfo[]>("serial_ports");

export const openSerial =
  (config: SerialConfig): Opener =>
  (_cols, _rows, onOutput, onExit) =>
    invoke<TerminalId>("serial_open", { config, ...channels(onOutput, onExit) });

export function serialSummary(c: SerialConfig): string {
  return `${c.baudRate} ${c.dataBits}${c.parity[0]?.toUpperCase() ?? "N"}${c.stopBits}`;
}

// ---------------------------------------------------------------- snippets

export interface SnippetInput {
  name: string;
  command: string;
  folder: string | null;
}

export interface Snippet extends SnippetInput {
  id: string;
}

export const listSnippets = () => invoke<Snippet[]>("snippets_list");
export const createSnippet = (input: SnippetInput) => invoke<Snippet>("snippet_create", { input });
export const updateSnippet = (id: string, input: SnippetInput) => invoke<Snippet>("snippet_update", { id, input });
export const deleteSnippet = (id: string) => invoke<void>("snippet_delete", { id });

export interface MacroStep {
  delayMs: number;
  data: string;
  /** Wait until the terminal shows this text before sending `data`. */
  waitFor?: string | null;
}

export interface MacroInput {
  name: string;
  steps: MacroStep[];
}

export interface Macro extends MacroInput {
  id: string;
}

export const listMacros = () => invoke<Macro[]>("macros_list");
export const createMacro = (input: MacroInput) => invoke<Macro>("macro_create", { input });
export const updateMacro = (id: string, input: MacroInput) => invoke<Macro>("macro_update", { id, input });
export const deleteMacro = (id: string) => invoke<void>("macro_delete", { id });

// ---------------------------------------------------------------- network tools

export interface TcpCheck {
  open: boolean;
  address: string | null;
  millis: number;
  error: string | null;
}

export const tcpCheck = (host: string, port: number) => invoke<TcpCheck>("net_tcp_check", { host, port });
export const dnsLookup = (name: string) => invoke<string[]>("net_dns_lookup", { name });

export function startProbe(
  kind: "ping" | "traceroute",
  host: string,
  onLine: (line: string) => void,
  onDone: (code: number | null) => void,
): Promise<number> {
  const line = new Channel<string>();
  line.onmessage = onLine;
  const done = new Channel<number | null>();
  done.onmessage = onDone;
  return invoke<number>("net_probe_start", { kind, host, onLine: line, onDone: done });
}

export const cancelProbe = (id: number) => invoke<boolean>("net_probe_cancel", { id });

export interface ScanDone {
  address: string | null;
  error: string | null;
  cancelled: boolean;
}

/** TCP connect scan ("22,80,8000-8010", at most 1024 ports); cancel with cancelProbe. */
export function startScan(
  host: string,
  ports: string,
  onResult: (r: { port: number; open: boolean }) => void,
  onDone: (d: ScanDone) => void,
): Promise<number> {
  const result = new Channel<{ port: number; open: boolean }>();
  result.onmessage = onResult;
  const done = new Channel<ScanDone>();
  done.onmessage = onDone;
  return invoke<number>("net_scan_start", { host, ports, onResult: result, onDone: done });
}

export interface LanHost {
  address: string;
  /** Ports that accepted a connection (of 22, 23, 80, 443, 445, 139, 3389, 5900, 8080, 8443). */
  openPorts: number[];
}

/** This computer's subnet as a /24 guess, or null. */
export const localSubnet = () => invoke<string | null>("net_local_subnet");
/** One address of one of this computer's interfaces. */
export interface NetAddress {
  interface: string;
  address: string;
  prefix: number;
  ipv6: boolean;
  loopback: boolean;
  linkLocal: boolean;
}
/** This computer's interfaces and addresses (read locally). */
export const netInterfaces = () => invoke<NetAddress[]>("net_interfaces");

/** Scans an IPv4 subnet (/22 to /30); cancel with `cancelProbe`. */
export function startLanScan(
  subnet: string,
  onHost: (h: LanHost) => void,
  onDone: (d: { macs: Record<string, string>; cancelled: boolean }) => void,
): Promise<number> {
  const host = new Channel<LanHost>();
  host.onmessage = onHost;
  const done = new Channel<{ macs: Record<string, string>; cancelled: boolean }>();
  done.onmessage = onDone;
  return invoke<number>("net_lan_scan_start", { subnet, onHost: host, onDone: done });
}

export interface BandwidthResult {
  bytes: number;
  seconds: number;
  bitsPerSecond: number;
  download: boolean;
}

/** Bandwidth test against an iperf3 server; cancel with `cancelProbe`. */
export function startBandwidth(
  host: string,
  port: number | null,
  seconds: number,
  download: boolean,
  onSample: (s: { second: number; bitsPerSecond: number }) => void,
  onDone: (d: { result: BandwidthResult | null; error: string | null; cancelled: boolean }) => void,
): Promise<number> {
  const sample = new Channel<{ second: number; bitsPerSecond: number }>();
  sample.onmessage = onSample;
  const done = new Channel<{ result: BandwidthResult | null; error: string | null; cancelled: boolean }>();
  done.onmessage = onDone;
  return invoke<number>("net_bandwidth_start", { host, port, seconds, download, onSample: sample, onDone: done });
}

/** Sends a Wake-on-LAN magic packet. */
export const wakeOnLan = (mac: string, broadcast: string | null) => invoke<void>("net_wake", { mac, broadcast });

// ---------------------------------------------------------------- file servers

export type { ServerInfo, ServerKind, ServerState };
/** One thing a client did on a file server. */
export type ServerActivity = ActivityEntry;

/** The folder the next file server shares, kept by the backend. */
export interface SharedFolder {
  path: string;
  /** True for the default "Termalith Share" folder in Downloads. */
  isDefault: boolean;
}

export const serverFolder = () => invoke<SharedFolder>("server_folder");
/** Shows the system folder dialog; cancelling keeps the current folder. */
export const serverPickFolder = () => invoke<SharedFolder>("server_pick_folder");
/** Shares a folder dropped onto the window (by token). */
export const serverUseDropped = (token: number) => invoke<SharedFolder>("server_use_dropped", { token });
export const serverResetFolder = () => invoke<SharedFolder>("server_reset_folder");
/** Starts a server for the folder `serverFolder` reports. */
export const serverStart = (request: {
  kind: ServerKind;
  lan: boolean;
  port: number | null;
  allowUploads: boolean;
  /** HTTP: ask clients for a user name and password (FTP always asks). */
  requireLogin: boolean;
  /** Empty or null is "termalith". */
  user: string | null;
  /** Empty or null makes a random password. */
  password: string | null;
}) => invoke<ServerInfo>("server_start", { request });
export const serverList = () => invoke<ServerState[]>("server_list");
export const serverStop = (id: number) => invoke<boolean>("server_stop", { id });
/** Opens a running server's folder (by id), or the folder the next server shares. */
export const serverOpenFolder = (id: number | null) => invoke<void>("server_open_folder", { id });

/** Saves terminal text to a new file in the logs folder; resolves to its path. */
export const saveTerminalOutput = (label: string, text: string) =>
  invoke<string>("terminal_save_output", { label, text });

// ---------------------------------------------------------------- remote desktop

export interface DesktopClient {
  name: string;
  /** The client reads the password before it starts (FreeRDP). */
  asksPasswordFirst: boolean;
}

export interface DesktopClients {
  rdp: DesktopClient | null;
  vnc: DesktopClient | null;
}

export type DesktopState = { kind: "running" } | { kind: "handedOff" } | { kind: "exited"; code: number | null };

export type DesktopInfo = DesktopState & {
  id: number;
  sessionId: string | null;
  label: string;
  protocol: "rdp" | "vnc";
  client: string;
  address: string;
  via: string | null;
};

export function desktopClients(): Promise<DesktopClients> {
  return invoke("desktop_clients");
}

export function openDesktop(sessionId: string, password?: string): Promise<DesktopInfo> {
  return invoke("desktop_open", { sessionId, password: password ?? null });
}

export function listDesktops(): Promise<DesktopInfo[]> {
  return invoke("desktop_list");
}

// Embedded RDP viewer (experimental, ADR-030).

export type EmbeddedEvent =
  | { kind: "connected"; width: number; height: number }
  | { kind: "clipboard"; text: string }
  /** The remote pointer's shape; `image` is RGBA, none means the normal arrow. */
  | { kind: "cursor"; hidden: boolean; image: CursorImage | null }
  | { kind: "closed"; reason: string | null };

export interface CursorImage {
  width: number;
  height: number;
  hotX: number;
  hotY: number;
  rgba: number[];
}

export type EmbeddedInput =
  | { kind: "move"; x: number; y: number }
  | { kind: "button"; button: number; down: boolean }
  | { kind: "wheel"; vertical: boolean; units: number }
  | { kind: "key"; scancode: number; down: boolean }
  | { kind: "text"; ch: string; down: boolean }
  | { kind: "releaseAll" };

/** A changed region: RGBA rows. */
export interface EmbeddedFrame {
  x: number;
  y: number;
  w: number;
  h: number;
  /** Size of the whole desktop this frame belongs to. */
  desktopWidth: number;
  desktopHeight: number;
  rgba: Uint8ClampedArray;
}

const FRAME_HEADER = 12;

/** Parses the frame wire format: x, y, w, h, desktop width, height (u16 LE), then RGBA. */
export function parseFrame(buf: ArrayBuffer): EmbeddedFrame | null {
  if (buf.byteLength < FRAME_HEADER) return null;
  const v = new DataView(buf);
  const [x, y, w, h, desktopWidth, desktopHeight] = [0, 2, 4, 6, 8, 10].map((o) => v.getUint16(o, true)) as [
    number,
    number,
    number,
    number,
    number,
    number,
  ];
  if (buf.byteLength !== FRAME_HEADER + w * h * 4 || w === 0 || h === 0) return null;
  return { x, y, w, h, desktopWidth, desktopHeight, rgba: new Uint8ClampedArray(buf, FRAME_HEADER) };
}

export function openEmbedded(
  sessionId: string,
  /** `null` tries the saved password. */
  password: string | null,
  savePassword: boolean,
  width: number,
  height: number,
  /** Display scale in percent (200 on a Retina screen). */
  scale: number,
  onFrame: (f: EmbeddedFrame) => void,
  onEvent: (e: EmbeddedEvent) => void,
): Promise<{ id: number; saveError?: string | null }> {
  const frames = new Channel<ArrayBuffer>();
  frames.onmessage = (buf) => {
    const f = parseFrame(buf);
    if (f) onFrame(f);
  };
  const events = new Channel<EmbeddedEvent>();
  events.onmessage = onEvent;
  return invoke("embedded_open", { login: { sessionId, password, savePassword }, width, height, scale, onFrame: frames, onEvent: events });
}

export const embeddedInput = (id: number, events: EmbeddedInput[]) => invoke<void>("embedded_input", { id, events });
export const embeddedAck = (id: number) => invoke<void>("embedded_ack", { id });
/** Offers text copied here to the remote computer. */
export const embeddedClipboard = (id: number, text: string) => invoke<void>("embedded_clipboard", { id, text });
export const embeddedResize = (id: number, width: number, height: number, scale: number) =>
  invoke<void>("embedded_resize", { id, width, height, scale });
export const closeEmbedded = (id: number) => invoke<void>("embedded_close", { id });

export function closeDesktop(id: number): Promise<void> {
  return invoke("desktop_close", { id });
}

// ---------------------------------------------------------------- session logs

export interface LogInfo {
  /** Plain-text log file, in the logs folder chosen by the backend. */
  path: string;
  bytes: number;
  dropped: number;
}

export function startLog(id: TerminalId, label: string): Promise<LogInfo> {
  return invoke("terminal_log_start", { id, label });
}

export function stopLog(id: TerminalId): Promise<LogInfo | null> {
  return invoke("terminal_log_stop", { id });
}

// ---------------------------------------------------------------- remote editor

/** Identifies the file content a save is based on (conflict detection). */
export interface EditVersion {
  size: number | null;
  modified: number | null;
}

export interface RemoteText {
  path: string;
  content: string;
  version: EditVersion;
}

export function readRemoteText(terminalId: TerminalId, dir: string, name: string): Promise<RemoteText> {
  return invoke("sftp_read_text", { terminalId, dir, name });
}

export function saveRemoteText(
  terminalId: TerminalId,
  dir: string,
  name: string,
  content: string,
  version: EditVersion,
): Promise<EditVersion> {
  return invoke("sftp_save_text", { terminalId, dir, name, content, version });
}

// ---------------------------------------------------------------- keyboard-interactive

export interface AuthPrompt {
  requestId: number;
  host: string;
  port: number;
  user: string;
  name: string;
  instructions: string;
  /** `echo: false` means a secret (masked input). */
  fields: { text: string; echo: boolean }[];
}

/** Sends the answers (or `null` to cancel the login). */
export function respondAuthPrompt(requestId: number, answers: string[] | null): Promise<boolean> {
  return invoke("auth_prompt_respond", { requestId, answers });
}

// ---------------------------------------------------------------- file operations

export const sftpMkdir = (terminalId: TerminalId, dir: string, name: string) =>
  invoke<void>("sftp_mkdir", { terminalId, dir, name });

/** Renames within `dir`; never replaces an existing entry. */
export const sftpRename = (terminalId: TerminalId, dir: string, from: string, to: string) =>
  invoke<void>("sftp_rename", { terminalId, dir, from, to });
/** Sets the permission bits of `name` in `dir` (SFTP only). */
export const sftpChmod = (terminalId: TerminalId, dir: string, name: string, mode: number) =>
  invoke<void>("sftp_chmod", { terminalId, dir, name, mode });

/** Deletes a file, symlink or empty folder. */
export const sftpDelete = (terminalId: TerminalId, dir: string, name: string) =>
  invoke<void>("sftp_delete", { terminalId, dir, name });

// ---------------------------------------------------------------- SSH keys

export interface KeyView {
  name: string;
  algorithm: string;
  fingerprint: string;
  comment: string;
  /** null when the private key file is missing or unreadable. */
  encrypted: boolean | null;
  hasPrivate: boolean;
}

export const listKeys = () => invoke<KeyView[]>("keys_list");

/** Generates `~/.ssh/<name>` (Ed25519); an empty passphrase leaves it unencrypted. */
export const generateKey = (name: string, comment: string, passphrase: string | null) =>
  invoke<KeyView>("key_generate", { name, comment, passphrase });

export const publicKeyText = (name: string) => invoke<string>("key_public", { name });

/** Adds the public key to authorized_keys on the server behind an SSH terminal. */
export const installKey = (terminalId: TerminalId, name: string) =>
  invoke<{ added: boolean; path: string }>("key_install", { terminalId, name });

// ---------------------------------------------------------------- telnet

/**
 * Opens a saved Telnet session (unencrypted). With automatic login the
 * password (typed, or saved when omitted) answers the device's prompt;
 * `savePassword` keeps a typed one once the login worked.
 */
export const telnetTerminal =
  (sessionId: string, password?: string, savePassword = false): Opener =>
  (cols, rows, onOutput, onExit) =>
    invoke<TerminalId>("telnet_open", { sessionId, password, savePassword, cols, rows, ...channels(onOutput, onExit) });

// ---------------------------------------------------------------- moved terminals (P8-10)

/**
 * Opens terminal `id` in a new window with the text it showed; the tab must
 * let go of it (without closing it) once this resolves.
 */
export const moveTerminalToWindow = (id: TerminalId, title: string, history: string) =>
  invoke<void>("terminal_move_to_window", { id, title, history });

/** In a moved terminal's window: shows what the tab showed, then takes over the output. */
export const movedTerminal =
  (id: TerminalId): Opener =>
  async (_cols, _rows, onOutput, onExit) => {
    const history = await invoke<string>("terminal_take_history", { id });
    if (history) onOutput(new TextEncoder().encode(history));
    return invoke<TerminalId>("terminal_attach", { id, ...channels(onOutput, onExit) });
  };

/** Connects a saved session without a shell, for a file browser tab. */
export function openFtpFiles(request: SshOpenRequest): Promise<SshOpened> {
  return invoke("ftp_files_open", { request });
}

/** Connects a saved S3 session for a file browser tab (ADR-040). */
export function openS3Files(request: SshOpenRequest): Promise<SshOpened> {
  return invoke("s3_files_open", { request });
}

// ---------------------------------------------------------------- credentials

export type { Credential };
/** Shared credentials (name, user name; never the password). */
export const listCredentials = () => invoke<Credential[]>("credentials_list");
/** Creates (no id) or changes a credential; a password is saved at once. Resolves to its id. */
export const saveCredential = (request: {
  id?: string;
  name: string;
  username: string;
  password?: string;
  clearPassword?: boolean;
}) => invoke<string>("credential_save", { request });
export const deleteCredential = (id: string) => invoke<void>("credential_delete", { id });

export function openSshFiles(request: SshOpenRequest): Promise<SshOpened> {
  return invoke("ssh_files_open", { request });
}

/** Opens an http(s) link from terminal output in the default browser. */
export const openWebLink = (url: string) => invoke<void>("open_web_link", { url });

// ---------------------------------------------------------------- crash reports

export interface CrashReport {
  /** File name; pass it back to dismiss the report. */
  id: string;
  kind: "backend" | "ui";
  /** Seconds since the Unix epoch. */
  time: number;
  summary: string;
  text: string;
}

export const crashReports = () => invoke<CrashReport[]>("crash_reports");
export const dismissCrashReports = (ids: string[]) => invoke<void>("crash_dismiss", { ids });
export const reportFrontendError = (message: string, details: string) =>
  invoke<void>("frontend_error", { message, details });

// ---------------------------------------------------------------- transfer history

export type { TransferRecord };

export const transferHistory = (limit = 200) => invoke<TransferRecord[]>("transfer_history", { limit });
export const clearTransferHistory = () => invoke<void>("transfer_history_clear");
