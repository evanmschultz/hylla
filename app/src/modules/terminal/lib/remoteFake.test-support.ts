import type {
  ConnectionEvents,
  ConnectionState,
  RemoteConnection,
} from "@/lib/remote/connection";
import { type Mock, vi } from "vitest";

type Listeners = {
  [K in keyof ConnectionEvents]: Set<(p: ConnectionEvents[K]) => void>;
};

export type FakeConnection = RemoteConnection & {
  attach: Mock<(sessionId: number) => void>;
  sendInput: Mock<(data: string | Uint8Array) => void>;
  close: Mock<() => void>;
  emit<K extends keyof ConnectionEvents>(
    type: K,
    payload: ConnectionEvents[K],
  ): void;
  listenerCount(): number;
};

export function fakeConnection(): FakeConnection {
  const listeners: Listeners = {
    sessions: new Set(),
    frame: new Set(),
    close: new Set(),
    error: new Set(),
  };
  let state: ConnectionState = "authenticated";
  return {
    get state() {
      return state;
    },
    transport: { kind: "native-sealed", insecure: false },
    on(type, fn) {
      listeners[type].add(fn);
      return () => {
        listeners[type].delete(fn);
      };
    },
    attach: vi.fn((_sessionId: number) => {
      state = "attached";
    }),
    sendInput: vi.fn((_data: string | Uint8Array) => {}),
    close: vi.fn(() => {
      state = "closed";
    }),
    emit(type, payload) {
      for (const fn of listeners[type]) fn(payload);
    },
    listenerCount() {
      return Object.values(listeners).reduce((n, s) => n + s.size, 0);
    },
  };
}
