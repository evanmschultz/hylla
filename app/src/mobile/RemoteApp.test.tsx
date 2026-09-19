// @vitest-environment jsdom

import {
  ConnectionError,
  type SocketEventMap,
  type WebSocketLike,
} from "@/lib/remote/connection";
import {
  CLIENT_TAG,
  CLOSE,
  decodeClientFrame,
  decodeClose,
  encodeServerFrame,
  type SessionInfo,
} from "@/lib/remote/frames";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { describeEnd } from "./endMessage";
import { RemoteApp } from "./RemoteApp";

const TOKEN = "0123456789abcdef".repeat(4);
const LINK = `http://192.168.1.20:4953/#t=${TOKEN}`;

const SESSIONS: SessionInfo[] = [
  { id: 3, cols: 120, rows: 40, shellPid: 4101 },
  { id: 7, cols: 80, rows: 24, shellPid: 4202 },
];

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

  serverSends(frame: Uint8Array): void {
    this.emit("message", { data: frame.slice().buffer });
  }

  /** Every client frame, decoded; the sealed link carries no AUTH. */
  frames() {
    if (this.sent.some((b) => b[0] === CLIENT_TAG.AUTH)) {
      throw new Error("an AUTH frame crossed the native link");
    }
    return this.sent.map((b) => decodeClientFrame(b));
  }

  inputs(): number[][] {
    return this.frames().flatMap((f) =>
      f.kind === "input" ? [Array.from(f.data)] : [],
    );
  }
}

function mountApp(): () => FakeSocket {
  const sockets: FakeSocket[] = [];
  render(
    <RemoteApp
      link={LINK}
      connectOptions={{
        openLink: (path) => {
          const s = new FakeSocket(path);
          sockets.push(s);
          return s;
        },
      }}
    />,
  );
  return () => {
    const s = sockets[sockets.length - 1];
    if (!s) throw new Error("no socket created");
    return s;
  };
}

function toSessionList(socket: FakeSocket): void {
  socket.emit("open", {});
  socket.serverSends(
    encodeServerFrame({ kind: "sessions", sessions: SESSIONS }),
  );
}

function attachTo(socket: FakeSocket, id: number): void {
  toSessionList(socket);
  fireEvent.click(
    screen.getByRole("button", { name: new RegExp(`session ${id}`, "i") }),
  );
}

const bytes = (s: string) => Array.from(new TextEncoder().encode(s));

beforeAll(() => {
  // jsdom lacks matchMedia, which xterm's renderer queries on open.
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
  // jsdom has no layout, so the grid-fit observer never fires; inert is faithful.
  globalThis.ResizeObserver ??= class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  };
});

afterEach(() => {
  cleanup();
});

describe("mobile remote screens", () => {
  it("a fake connection delivering SESSIONS renders the list", () => {
    const socket = mountApp();
    toSessionList(socket());

    const list = screen.getByRole("list", { name: /desktop sessions/i });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(items[0].textContent).toMatch(/session 3/i);
    expect(items[0].textContent).toMatch(/120.*40/);
    expect(items[1].textContent).toMatch(/session 7/i);
  });

  it("tapping a session attaches (ATTACH sent)", () => {
    const socket = mountApp();
    attachTo(socket(), 7);

    expect(socket().frames()).toEqual([{ kind: "attach", sessionId: 7 }]);
    expect(screen.getByRole("toolbar", { name: /keys/i })).toBeTruthy();
    expect(screen.queryByRole("list", { name: /desktop sessions/i })).toBe(
      null,
    );
  });

  it("desktop output renders in the attached xterm grid at the desktop's size", async () => {
    const socket = mountApp();
    attachTo(socket(), 3);

    socket().serverSends(
      encodeServerFrame({ kind: "size", cols: 100, rows: 30 }),
    );
    socket().serverSends(
      encodeServerFrame({
        kind: "output",
        data: new TextEncoder().encode("hello from desktop"),
      }),
    );

    await waitFor(() =>
      expect(document.querySelector(".xterm-rows")?.textContent).toMatch(
        /hello from desktop/,
      ),
    );
    expect(document.querySelectorAll(".xterm-rows > div")).toHaveLength(30);
  });

  it("a key-bar tap sends the exact bytes", () => {
    const socket = mountApp();
    attachTo(socket(), 3);
    const bar = screen.getByRole("toolbar", { name: /keys/i });
    const tap = (name: string) =>
      fireEvent.click(within(bar).getByRole("button", { name }));

    tap("Esc");
    tap("Tab");
    tap("Up");
    tap("Down");
    tap("Right");
    tap("Left");
    tap("Ctrl");
    tap("Up");

    expect(socket().inputs()).toEqual([
      [0x1b],
      [0x09],
      bytes("\x1b[A"),
      bytes("\x1b[B"),
      bytes("\x1b[C"),
      bytes("\x1b[D"),
      bytes("\x1b[1;5A"),
    ]);
  });

  it("an armed Ctrl turns the next typed character into its control byte", () => {
    const socket = mountApp();
    attachTo(socket(), 3);
    const bar = screen.getByRole("toolbar", { name: /keys/i });
    const ctrl = within(bar).getByRole("button", { name: "Ctrl" });

    fireEvent.click(ctrl);
    expect(ctrl.getAttribute("aria-pressed")).toBe("true");
    const textarea = document.querySelector<HTMLTextAreaElement>(
      ".xterm-helper-textarea",
    );
    if (!textarea) throw new Error("xterm input textarea not mounted");
    act(() => {
      fireEvent.keyDown(textarea, { key: "c", keyCode: 67 });
    });

    expect(socket().inputs()).toEqual([[0x03]]);
    expect(ctrl.getAttribute("aria-pressed")).toBe("false");
  });

  it("a close code renders its alert", () => {
    const socket = mountApp();
    attachTo(socket(), 3);

    socket().emit("close", {
      code: CLOSE.OPERATOR_BUSY,
      reason: "operator_busy",
    });

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toMatch(/another device is typing/i);
    expect(alert.textContent).toMatch(/4003/);
  });

  it("a close before the session list renders its own alert", () => {
    const socket = mountApp();
    socket().emit("open", {});

    socket().emit("close", { code: CLOSE.REJECTED, reason: "" });

    expect(screen.getByRole("alert").textContent).toMatch(
      /refused this pairing/i,
    );
    expect(screen.getByRole("button", { name: /reconnect/i })).toBeTruthy();
  });

  it("the native sealed link shows no INSECURE label on any screen", () => {
    const socket = mountApp();
    expect(screen.queryByText(/insecure/i)).toBe(null);
    toSessionList(socket());
    expect(screen.queryByText(/insecure/i)).toBe(null);
    fireEvent.click(screen.getByRole("button", { name: /session 3/i }));
    expect(screen.queryByText(/insecure/i)).toBe(null);
  });

  it("every close code and connection failure maps to a distinct message", () => {
    const codes = [
      CLOSE.REJECTED,
      CLOSE.DEAD_VIEWER,
      CLOSE.OPERATOR_BUSY,
      CLOSE.UNKNOWN_SESSION,
      CLOSE.SESSION_ENDED,
      CLOSE.UNSUPPORTED,
      1000,
      1006,
      4999,
    ];
    const titles = codes.map(
      (code) => describeEnd(decodeClose(code, ""), null).title,
    );
    const failures = (
      [
        "bad-link",
        "closed-before-auth",
        "protocol",
        "transport",
        "state",
      ] as const
    ).map(
      (kind) => describeEnd(null, new ConnectionError(kind, "detail")).title,
    );
    const all = [...titles, ...failures];
    expect(new Set(all).size).toBe(all.length);
  });
});
