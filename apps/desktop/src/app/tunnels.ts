import { useCallback, useRef } from "react";
import { type TerminalId, type TunnelInfo, type TunnelSpec, isIpcError, listTunnels, startTunnel } from "../terminal/api";
import type { Tab } from "./tabs";

/** What starts `t` again on a new connection, on the port it has now ("auto" included). */
export function specOf(t: TunnelInfo): TunnelSpec {
  const common = { localPort: Number(/:(\d+)$/.exec(t.localAddress)?.[1] ?? 0), allowRemoteClients: t.exposed };
  if (t.kind === "local") return { kind: "local", remoteHost: t.remoteHost, remotePort: t.remotePort, ...common };
  if (t.kind === "remote") return { kind: "remote", targetHost: t.targetHost, targetPort: t.targetPort, ...common };
  return { kind: "socks", ...common };
}

/**
 * Tunnels of reconnected tabs: they end with the old connection and start
 * again on the new one. `keep` is called before the old tab goes, `restore`
 * once the new one is connected; it may fail to connect several times first.
 */
export function useTunnelsAcrossReconnects(notify: (message: string) => void) {
  const kept = useRef(new Map<number, Promise<TunnelSpec[]>>());
  const keep = useCallback((old: Pick<Tab, "key" | "terminalId">, now: number) => {
    const specs =
      kept.current.get(old.key) ??
      (old.terminalId === undefined ? undefined : listTunnels(old.terminalId).then((l) => l.map(specOf), () => []));
    kept.current.delete(old.key);
    if (specs) kept.current.set(now, specs);
  }, []);
  const restore = useCallback(
    async (key: number, id: TerminalId) => {
      const specs = await kept.current.get(key);
      kept.current.delete(key);
      const failed: string[] = [];
      for (const spec of specs ?? []) {
        await startTunnel(id, spec).catch((e) => failed.push(`port ${spec.localPort}: ${isIpcError(e) ? e.message : String(e)}`));
      }
      if (failed.length) notify(`Not every tunnel could be started again (${failed.join("; ")}).`);
    },
    [notify],
  );
  return { keep, restore };
}
