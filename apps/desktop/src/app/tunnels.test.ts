import { describe, expect, it } from "vitest";
import type { TunnelInfo, TunnelKind } from "../terminal/api";
import { specOf } from "./tunnels";

const info = (kind: TunnelKind, localAddress: string, exposed = false): TunnelInfo => ({
  ...kind,
  id: 3,
  terminalId: 7,
  localAddress,
  exposed,
  activeConnections: 1,
  totalConnections: 9,
});

describe("starting a tunnel again", () => {
  it("keeps the target, the port in use and who may connect", () => {
    const local: TunnelKind = { kind: "local", remoteHost: "db", remotePort: 5432 };
    expect(specOf(info(local, "127.0.0.1:50123"))).toEqual({ ...local, localPort: 50123, allowRemoteClients: false });
    const remote: TunnelKind = { kind: "remote", targetHost: "localhost", targetPort: 80 };
    expect(specOf(info(remote, "server:0.0.0.0:8080", true))).toEqual({ ...remote, localPort: 8080, allowRemoteClients: true });
    expect(specOf(info({ kind: "socks" }, "0.0.0.0:1080", true))).toEqual({ kind: "socks", localPort: 1080, allowRemoteClients: true });
  });
});
