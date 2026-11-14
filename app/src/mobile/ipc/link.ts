import { setLinkStatus } from "@/lib/remote/linkStatus";
import { paceOf } from "@/lib/remote/quietCalls";
import type { RpcClient } from "@/lib/remote/rpcClient";
import { setRemoteInvoker } from "./routes";

let installed: RpcClient | null = null;

/**
 * Routes every desktop command through `client` until its link ends; after
 * that the shim refuses them as not connected rather than holding a dead link.
 * A command on the quiet list is sent marked quiet, whatever led to it, so
 * it does not start or extend the native link's typing cover.
 */
export function installRpcLink(client: RpcClient): void {
  installed = client;
  setRemoteInvoker((cmd, args, options) => {
    const pace = paceOf(cmd);
    return client.invoke(
      cmd,
      args,
      pace === undefined ? options : { ...options, pace },
    );
  });
  setLinkStatus("live");
  // Registered first, so whatever the client's close ends downstream already
  // knows the link, not the session, is what went away.
  client.onClose(() => {
    // A newer link may already be installed; its invoker is not this one's to clear.
    if (installed !== client) return;
    installed = null;
    setRemoteInvoker(null);
    setLinkStatus("lost");
  });
}
