// @vitest-environment jsdom

import { CLIENT_TAG, decodeClientFrame } from "@/lib/remote/frames";
import type {
  SocketEventMap,
  WebSocketLike,
} from "@/lib/remote/connection";
import { encodeServerFrame } from "@/lib/remote/frames";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { RemoteApp } from "./RemoteApp";

const LINK = `http://192.168.1.20:4953/#t=${"0123456789abcdef".repeat(4)}`;

class FakeSocket implements WebSocketLike {
  binaryType: BinaryType = "blob";
  readonly sent: Uint8Array[] = [];
  private readonly listeners: {
    [K in keyof SocketEventMap]: Array<(ev: SocketEventMap[K]) => void>;
  } = { open: [], message: [], close: [], error: [] };
  constructor(readonly url: string) {}
  addEventListener<K extends keyof SocketEventMap>(
    type: K,
    fn: (ev: SocketEventMap[K]) => void,
  ): void {
    this.listeners[type].push(fn);
  }
  send(data: Uint8Array<ArrayBuffer>): void {
    this.sent.push(Uint8Array.from(data));
  }
  close(): void {}
  emit<K extends keyof SocketEventMap>(type: K, ev: SocketEventMap[K]): void {
    act(() => {
      for (const fn of this.listeners[type]) fn(ev);
    });
  }
  typed(): string {
    return this.sent
      .filter((b) => b[0] !== CLIENT_TAG.AUTH)
      .map((b) => decodeClientFrame(b))
      .flatMap((f) => (f.kind === "input" ? [f.data] : []))
      .map((d) => new TextDecoder().decode(d))
      .join("");
  }
}

function attached(): { socket: FakeSocket; ta: HTMLTextAreaElement } {
  let socket: FakeSocket | null = null;
  render(
    <RemoteApp
      link={LINK}
      connectOptions={{
        createSocket: (url) => {
          socket = new FakeSocket(url);
          return socket;
        },
      }}
    />,
  );
  const s = socket as FakeSocket | null;
  if (!s) throw new Error("no socket");
  s.emit("open", {});
  s.emit("message", {
    data: encodeServerFrame({
      kind: "sessions",
      sessions: [{ id: 3, cols: 80, rows: 24, shellPid: 1 }],
    }).slice().buffer,
  });
  fireEvent.click(screen.getByRole("button", { name: /session 3/i }));
  const ta = document.querySelector<HTMLTextAreaElement>(
    ".xterm-helper-textarea",
  );
  if (!ta) throw new Error("xterm textarea not mounted");
  return { socket: s, ta };
}

/** WebKit mutates the textarea before `input` fires; the helper mirrors that order. */
function insert(ta: HTMLTextAreaElement, data: string, inputType = "insertText") {
  ta.value += data;
  ta.dispatchEvent(
    new InputEvent("input", { data, inputType, bubbles: true, composed: true }),
  );
}

const tick = () => act(() => new Promise((r) => setTimeout(r, 5)));

beforeAll(() => {
  window.matchMedia ??= ((query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  })) as typeof window.matchMedia;
  globalThis.ResizeObserver ??= class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  };
});

afterEach(() => cleanup());

describe("iOS software keyboard input reaches the desktop exactly once", () => {
  it("insertText with no keydown", async () => {
    const { socket, ta } = attached();
    for (const c of "echo") insert(ta, c);
    await tick();
    expect(socket.typed()).toBe("echo");
  });

  it("keydown 229 then insertText", async () => {
    const { socket, ta } = attached();
    for (const c of "ab") {
      fireEvent.keyDown(ta, { key: "Unidentified", keyCode: 229 });
      insert(ta, c);
      fireEvent.keyUp(ta, { key: "Unidentified", keyCode: 229 });
      await tick();
    }
    expect(socket.typed()).toBe("ab");
  });

  it("composition: start, insertCompositionText, end", async () => {
    const { socket, ta } = attached();
    ta.dispatchEvent(new CompositionEvent("compositionstart", { data: "" }));
    ta.dispatchEvent(new CompositionEvent("compositionupdate", { data: "é" }));
    insert(ta, "é", "insertCompositionText");
    ta.dispatchEvent(new CompositionEvent("compositionend", { data: "é" }));
    await tick();
    expect(socket.typed()).toBe("é");
  });
});
