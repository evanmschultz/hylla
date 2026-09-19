import type { RpcClient } from "@/lib/remote/rpcClient";
import { setRemoteInvoker } from "./routes";

let installed: RpcClient | null = null;

/**
 * Routes every desktop command through `client` until its link ends; after
 * that the shim refuses them as not connected rather than holding a dead link.
 */
export function installRpcLink(client: RpcClient): void {
  installed = client;
  setRemoteInvoker((cmd, args, options) => client.invoke(cmd, args, options));
  client.onClose(() => {
    // A newer link may already be installed; its invoker is not this one's to clear.
    if (installed !== client) return;
    installed = null;
    setRemoteInvoker(null);
  });
}
