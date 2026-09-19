import {
  ConnectionError,
  parsePairingLink,
  type WebSocketLike,
} from "@/lib/remote/connection";
import { decodeClose, encodeClientFrame } from "@/lib/remote/frames";
import { createRpcClient, type RpcClient } from "@/lib/remote/rpcClient";

export interface DialOptions {
  /** Test seam: a socket factory in place of the browser WebSocket. */
  createSocket?: (url: string) => WebSocketLike;
}

/**
 * Opens the desktop's `/rpc` and proves the pairing token as its first frame.
 * The desktop answers AUTH with nothing, so a refused token surfaces later as
 * the client's close; only a socket that never opens rejects here.
 */
export function dialDesktop(
  link: string,
  options: DialOptions = {},
): Promise<RpcClient> {
  let endpoint: ReturnType<typeof parsePairingLink>;
  try {
    endpoint = parsePairingLink(link);
  } catch (e) {
    return Promise.reject(e);
  }
  const url = new URL("/rpc", endpoint.wsUrl).href;
  const create =
    options.createSocket ?? ((u: string) => new WebSocket(u) as WebSocketLike);
  return new Promise((resolve, reject) => {
    let socket: WebSocketLike;
    try {
      socket = create(url);
    } catch (e) {
      reject(e);
      return;
    }
    socket.binaryType = "arraybuffer";
    let opened = false;
    socket.addEventListener("open", () => {
      opened = true;
      try {
        socket.send(encodeClientFrame({ kind: "auth", token: endpoint.token }));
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
          `the desktop at ${new URL(url).host} did not answer (${ev.code})`,
          decodeClose(ev.code, ev.reason),
        ),
      );
    });
  });
}
