import { ConnectionError, type WebSocketLike } from "@/lib/remote/connection";
import { type CloseInfo, decodeClose } from "@/lib/remote/frames";
import {
  LocalNetworkBlocked,
  openNativeLink,
  PhoneLinkError,
} from "@/lib/remote/nativeLink";
import { createRpcClient, type RpcClient } from "@/lib/remote/rpcClient";

/** The desktop's command endpoint; the sealed handshake binds it. */
export const RPC_PATH = "/rpc";

export interface DialOptions {
  /** Test seam: opens the link at a desktop endpoint path in place of the native link. */
  openLink?: (path: string) => WebSocketLike;
}

/**
 * A dial this phone refused before any socket: the close code says only that the
 * link failed, so the native reason travels beside it rather than being read back
 * out of prose.
 */
export class PhoneDialError extends ConnectionError {
  constructor(
    readonly phoneFault: PhoneLinkError,
    close?: CloseInfo,
  ) {
    super("closed-before-auth", phoneFault.message, close);
  }
}

/** A desktop not reached because iOS blocked the LAN dial; see {@link LocalNetworkBlocked}. */
export class LocalNetworkDialError extends ConnectionError {}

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
    // The link reports its own refusal here, before the close it then emits.
    let phone: PhoneLinkError | null = null;
    let blocked: LocalNetworkBlocked | null = null;
    socket.addEventListener("error", (e) => {
      if (e instanceof PhoneLinkError) phone = e;
      if (e instanceof LocalNetworkBlocked) blocked = e;
    });
    socket.addEventListener("open", () => {
      opened = true;
      try {
        const maxFrame = socket.maxFrame;
        if (typeof maxFrame !== "number") {
          throw new ConnectionError(
            "closed-before-auth",
            "the link opened without the desktop's frame bound, so nothing can be framed to it",
          );
        }
        resolve(createRpcClient(socket, { maxFrame, acceptSplits: true }));
      } catch (e) {
        socket.close(1000);
        reject(e);
      }
    });
    socket.addEventListener("close", (ev) => {
      if (opened) return;
      const close = decodeClose(ev.code, ev.reason);
      if (blocked !== null) {
        reject(
          new LocalNetworkDialError(
            "closed-before-auth",
            blocked.message,
            close,
          ),
        );
        return;
      }
      reject(
        phone === null
          ? new ConnectionError(
              "closed-before-auth",
              `the desktop did not answer (${ev.code}${ev.reason ? ` ${ev.reason}` : ""})`,
              close,
            )
          : new PhoneDialError(phone, close),
      );
    });
  });
}
