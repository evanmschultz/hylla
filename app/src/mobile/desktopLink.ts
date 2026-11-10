import {
  ConnectionError,
  type LinkRoute,
  type WebSocketLike,
} from "@/lib/remote/connection";
import { type CloseInfo, decodeClose } from "@/lib/remote/frames";
import {
  LocalNetworkBlocked,
  openNativeLink,
  PhoneLinkError,
} from "@/lib/remote/nativeLink";
import { createRpcClient, type RpcClient } from "@/lib/remote/rpcClient";
import { invoke } from "@tauri-apps/api/core";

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
 * Where this phone would leave from to reach each address its desktop is
 * pinned at, as one line (`link_path` in
 * `mobile/src-tauri/src/link_commands.rs`). It changes exactly when the
 * phone's networks do.
 */
export function linkPath(): Promise<string> {
  return invoke<string>("link_path");
}

/**
 * Asks the desktop, over the live link, where this phone should dial it
 * (`rpc_routes`), and pins that. Nothing listed keeps the pin as it is: a
 * desktop that cannot say leaves the phone dialling what already worked.
 */
export async function refreshRoutes(client: RpcClient): Promise<void> {
  const answer = await client.invoke<{ addrs?: unknown }>("rpc_routes");
  const addrs = Array.isArray(answer?.addrs)
    ? answer.addrs.filter((a): a is string => typeof a === "string")
    : [];
  if (addrs.length === 0) return;
  await invoke("link_repin", { addrs });
}

/**
 * A live link, which of the desktop's networks it runs over, and the way to end
 * it when it has stopped answering and a sealed close would only wait on it too.
 */
export type DesktopClient = RpcClient & {
  readonly route: LinkRoute | null;
  abandon(): void;
};

/**
 * Opens the pinned desktop's `/rpc` over the native sealed link. The handshake
 * is the admission, so the client is live as soon as the link opens; a link
 * that never opens rejects here with the native side's reason.
 */
export function dialDesktop(options: DialOptions = {}): Promise<DesktopClient> {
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
        resolve(
          Object.assign(
            createRpcClient(socket, { maxFrame, acceptSplits: true }),
            {
              route: socket.route ?? null,
              abandon: () => socket.abandon?.(),
            },
          ),
        );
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
              `the computer did not answer (${ev.code}${ev.reason ? ` ${ev.reason}` : ""})`,
              close,
            )
          : new PhoneDialError(phone, close),
      );
    });
  });
}
