/**
 * The socket under a real `RpcClient`, held from the desktop's side: every
 * frame the phone sends arrives decoded in `sent`, and the desktop's replies
 * and closes go back through the socket's own events. The socket is the
 * boundary; the client, its framing and everything above it are the real code.
 * The same client against the real desktop is `app/src-tauri/src/modules/remote/link_contract.rs`.
 */

import type { SocketEventMap, WebSocketLike } from "./connection";
import { SHIPPED_MAX_FRAME } from "./frameBound.test-support";
import {
  type DesktopFrame,
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "./rpcFrames";

export type DesktopSocket = {
  socket: WebSocketLike;
  /** Every frame the phone sent, decoded, oldest first. */
  sent: PhoneFrame[];
  fire<K extends keyof SocketEventMap>(k: K, ev: SocketEventMap[K]): void;
  /** One desktop frame back to the phone. */
  deliver(frame: DesktopFrame): void;
  /** Answers the latest call with `value`, as the desktop's OK_JSON does. */
  answer(value: unknown): void;
  /** Refuses the latest call with the desktop's own words. */
  refuse(message: string): void;
};

export function desktopSocket(): DesktopSocket {
  const sent: PhoneFrame[] = [];
  const on: Partial<Record<keyof SocketEventMap, (ev: never) => void>> = {};
  const socket: WebSocketLike = {
    url: "ws://desktop.test/rpc",
    binaryType: "blob",
    maxFrame: SHIPPED_MAX_FRAME,
    addEventListener(type, fn) {
      on[type] = fn as (ev: never) => void;
    },
    send: (data) => sent.push(decodePhoneFrame(data, SHIPPED_MAX_FRAME)),
    close() {},
  };
  const fire = <K extends keyof SocketEventMap>(k: K, ev: SocketEventMap[K]) =>
    (on[k] as ((e: SocketEventMap[K]) => void) | undefined)?.(ev);
  const deliver = (frame: DesktopFrame) =>
    fire("message", {
      data: encodeDesktopFrame(frame, SHIPPED_MAX_FRAME).buffer,
    });
  const latest = () => {
    const call = sent[sent.length - 1];
    if (call === undefined) throw new Error("the phone has sent no call");
    return call;
  };
  return {
    socket,
    sent,
    fire,
    deliver,
    answer: (value) => deliver({ kind: "OK_JSON", id: latest().id, value }),
    refuse: (message) => deliver({ kind: "ERR", id: latest().id, message }),
  };
}
