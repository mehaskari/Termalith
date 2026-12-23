import { useEffect, useState } from "react";
import { serverStats, serverStatsStop, type ServerStats } from "../terminal/api";
import { formatBytes } from "./monitorFormat";

const INTERVAL_MS = 3000;
/** Failed samples in a row before the monitor says it does not work here. */
const GIVE_UP_AFTER = 3;

/** CPU, memory, disk and network of the server behind an SSH terminal. */
export function ServerMonitor({ terminalId, active }: { terminalId: number; active: boolean }) {
  const [stats, setStats] = useState<ServerStats | null>(null);
  const [state, setState] = useState<"waiting" | "ok" | "unsupported">("waiting");

  useEffect(() => {
    if (!active) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let worked = false;
    let failures = 0;
    // The next sample is timed from the end of the last, so slow servers
    // never pile up requests.
    const tick = async () => {
      try {
        const s = await serverStats(terminalId);
        if (stopped) return;
        setStats(s);
        setState(s ? "ok" : "unsupported");
        if (!s) return;
        worked = true;
        failures = 0;
      } catch {
        if (stopped) return;
        // A busy server misses a sample now and then: keep the last values
        // and try again.
        failures += 1;
        if (!worked && failures >= GIVE_UP_AFTER) {
          setState("unsupported");
          return;
        }
      }
      timer = setTimeout(() => void tick(), INTERVAL_MS);
    };
    void tick();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [active, terminalId]);

  useEffect(() => () => void serverStatsStop(terminalId).catch(() => {}), [terminalId]);

  if (state === "waiting") return null;
  if (state === "unsupported" || !stats)
    return <div className="server-monitor">The server monitor works on Linux, macOS and FreeBSD servers.</div>;
  return (
    <div className="server-monitor" role="status" aria-label="Server monitor" aria-live="off">
      <span>CPU {stats.cpuPercent === null ? "…" : `${Math.round(stats.cpuPercent)}%`}</span>
      <span>Load {Number.isFinite(stats.load1) ? stats.load1.toFixed(2) : "…"}</span>
      <span>
        Memory {formatBytes(stats.memUsed)} / {formatBytes(stats.memTotal)}
      </span>
      <span>
        Disk / {formatBytes(stats.diskUsed)} / {formatBytes(stats.diskTotal)}
      </span>
      <span>
        ↓ {stats.rxPerSec === null ? "…" : `${formatBytes(stats.rxPerSec)}/s`} ↑{" "}
        {stats.txPerSec === null ? "…" : `${formatBytes(stats.txPerSec)}/s`}
      </span>
    </div>
  );
}
