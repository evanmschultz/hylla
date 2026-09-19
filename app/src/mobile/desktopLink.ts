import { ConnectionError, type WebSocketLike } from "@/lib/remote/connection";
import { decodeClose } from "@/lib/remote/frames";
import { openNativeLink } from "@/lib/remote/nativeLink";
import { createRpcClient, type RpcClient } from "@/lib/remote/rpcClient";

/** The desktop's command endpoint; the sealed handshake binds it. */
export const RPC_PATH = "/rpc";

export interface DialOptions {
  /** Test seam: opens the link at a desktop endpoint path in place of the native link. */
  openLink?: (path: string) => WebSocketLike;
}

/**
 * Opens the pinned desktop's `/rpc` over the native sealed link. The handshake
 * is the admission, so the client is live as soon as the link opens; a link
 * that never opens rejects here with the native side's reason.
 */
export function dialDesktop(options: DialOptions = {}): Promise<RpcClient> {
  const open = options.openLink ?? openNativeLink;
  return new Promise((resolve, reject) => {
    let socket: WebSocketLike;
    try {
      socket = open(RPC_PATH);
    } catch (e) {
      reject(e);
      return;
    }
    socket.binaryType = "arraybuffer";
    let opened = false;
    socket.addEventListener("open", () => {
      opened = true;
      try {
        resolve(createRpcClient(socket));
      } catch (e) {
        socket.close(1000);
        reject(e);
      }
    });
    socket.addEventListener("close", (ev) => {
      if (opened) return;
      reject(
        new ConnectionError(
          "closed-before-auth",
          `the desktop did not answer (${ev.code}${ev.reason ? ` ${ev.reason}` : ""})`,
          decodeClose(ev.code, ev.reason),
        ),
      );
    });
  });
}
