/**
 * What a terminal test stands in for, and nothing else: the desktop across
 * Tauri's IPC, the browser APIs jsdom lacks, and xterm's WebGL renderer, which
 * jsdom cannot draw. xterm itself and every Hylla module in between run as
 * shipped.
 *
 * A test mocks the WebGL addon with this module:
 *   vi.mock("@xterm/addon-webgl", () => import("<path>/terminalBoundary.test-support"));
 */

import { connect, type RemoteConnection } from "@/lib/remote/connection";
import {
  decodeClientFrame,
  encodeServerFrame,
  type ServerFrame,
  type SessionInfo,
} from "@/lib/remote/frames";
import type { LinkEnd } from "@/lib/remote/nativeLink";
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import { vi } from "vitest";
import type { RemoteTarget } from "./lib/remote-bridge";
import type { AcquireParams, SlotAdapter } from "./lib/rendererPool";

export type IpcCall = { cmd: string; args: unknown };
export type IpcAnswer = (cmd: string, args: unknown) => unknown;

type Internals = { runCallback(id: number, data: unknown): void };

function internals(): Internals {
  return (window as unknown as { __TAURI_INTERNALS__: Internals })
    .__TAURI_INTERNALS__;
}

const refuse: IpcAnswer = (cmd) => {
  throw new Error(`unanswered IPC command: ${cmd}`);
};

/**
 * The desktop as the webview reaches it. `answer` replies to each command;
 * events the webview listens for are held here, so `emit` delivers one as the
 * desktop's would arrive. Installed ONCE per file, before the modules under
 * test load: they subscribe as they load, and a second `mockIPC` (or
 * `clearMocks`) drops every callback those subscriptions registered.
 */
export class DesktopIpc {
  /** Every command the webview sent, events excluded, in order. */
  readonly calls: IpcCall[] = [];
  answer: IpcAnswer = refuse;
  /** Why the desktop refuses a subscription to `event`; null subscribes. */
  refuseListen: (event: string) => unknown = () => null;
  private readonly heard = new Map<string, number[]>();

  /** Answers for the webview `label`, which `getCurrentWebview` reads. */
  install(label = "main"): this {
    mockIPC((cmd, args) => this.handle(cmd, args));
    mockWindows(label);
    return this;
  }

  /** Forgets the commands and the answer; subscriptions stay with their modules. */
  reset(answer: IpcAnswer = refuse): void {
    this.calls.length = 0;
    this.answer = answer;
  }

  private handle(cmd: string, raw: unknown): unknown {
    const args = (raw ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "plugin:event|listen": {
        const event = args.event as string;
        const why = this.refuseListen(event);
        if (why !== null) throw why;
        const id = args.handler as number;
        this.heard.set(event, [...(this.heard.get(event) ?? []), id]);
        return id;
      }
      case "plugin:event|unlisten": {
        const event = args.event as string;
        const ids = this.heard.get(event) ?? [];
        this.heard.set(
          event,
          ids.filter((id) => id !== args.eventId),
        );
        return null;
      }
      case "plugin:event|emit":
        this.emit(args.event as string, args.payload);
        return null;
    }
    this.calls.push({ cmd, args: raw });
    return this.answer(cmd, raw);
  }

  /** The desktop emitting `event` to this window. */
  emit(event: string, payload: unknown): void {
    for (const id of this.heard.get(event) ?? []) {
      internals().runCallback(id, { event, id, payload });
    }
  }

  /** How many subscriptions to `event` are live. */
  listening(event: string): number {
    return this.heard.get(event)?.length ?? 0;
  }

  /** The commands sent, by name. */
  commands(): string[] {
    return this.calls.map((c) => c.cmd);
  }

  /** The arguments of every `cmd` sent. */
  argsOf(cmd: string): unknown[] {
    return this.calls.filter((c) => c.cmd === cmd).map((c) => c.args);
  }
}

/**
 * The phone's sealed link to its desktop, as the native `link_*` commands
 * answer it (`FakeNativeLink`): the real `connect()` and the native link
 * module ride it. Every other command goes to `other`.
 */
export class LinkedDesktop {
  readonly link = new FakeNativeLink();

  constructor(ipc: DesktopIpc, other: IpcAnswer = refuse) {
    ipc.answer = (cmd, args) =>
      cmd.startsWith("link_") || cmd.startsWith("phone_")
        ? this.link.handle(cmd, args)
        : other(cmd, args);
  }

  /** A terminal connection the desktop has answered with its sessions. */
  async open(
    sessions: SessionInfo[] = [{ id: 1, cols: 80, rows: 24, shellPid: 4242 }],
  ): Promise<RemoteConnection> {
    const connection = connect();
    await vi.waitFor(() => {
      if (!this.link.live) throw new Error("the link is not open yet");
    });
    this.send({ kind: "sessions", sessions });
    await vi.waitFor(() => {
      if (connection.state !== "authenticated") {
        throw new Error(`the connection is ${connection.state}`);
      }
    });
    return connection;
  }

  /** One frame from the desktop. */
  send(frame: ServerFrame): void {
    this.link.deliver(encodeServerFrame(frame));
  }

  /** The link's last message: the desktop's close, or the link failing. */
  end(last: LinkEnd): void {
    this.link.end(last);
  }

  /** What this phone typed into the attached session, frame by frame. */
  typed(): string[] {
    return this.link.sent.flatMap((b) => {
      const f = decodeClientFrame(b);
      return f.kind === "input" ? [new TextDecoder().decode(f.data)] : [];
    });
  }

  /** Each session this phone attached, in order. */
  attached(): number[] {
    return this.link.sent.flatMap((b) => {
      const f = decodeClientFrame(b);
      return f.kind === "attach" ? [f.sessionId] : [];
    });
  }
}

/** `remote_pty_attach`'s reply: the desktop's size and its declared resend bound. */
export const ATTACH_REPLY = { cols: 80, rows: 24, typingWaitLimitMs: 10_000 };

/**
 * A desktop terminal this phone mirrors: the real `desktopSession`, attached
 * to `pty` over `remote_pty_attach`, which the desktop answers at once unless
 * `answerAttach` is false. Its stream is up once the attach is answered over a
 * live link, and goes while the link is away. Every other command goes to
 * `other`.
 */
export async function mirroredSession(
  ipc: DesktopIpc,
  pty: number,
  { answerAttach = true, other = refuse as IpcAnswer } = {},
) {
  const { setLinkStatus } = await import("@/lib/remote/linkStatus");
  const desktop = new DesktopMirror(ipc, other);
  if (!answerAttach) desktop.attachReply = () => new Promise(() => {});
  setLinkStatus("live");
  const connection = await desktop.connection();
  connection.attach(pty);
  return {
    connection,
    desktop,
    /** The link coming back (true) or going away (false). */
    link(live: boolean) {
      setLinkStatus(live ? "live" : "lost");
    },
    /** This phone closing the view, as a tab closing does. */
    end() {
      connection.close();
    },
  };
}

/** Tauri's wire form of a raw callback handed as a command argument. */
const CHANNEL_PREFIX = "__CHANNEL__:";

/**
 * The desktop side of the phone's mirrored terminals: `remote_pty_attach`
 * answered with `attachReply`, its stream carried on the callback the attach
 * hands over, typing taken by `pty_write`. Every other command goes to
 * `other`. `connection()` is the real `desktopSession` a phone mirrors with.
 */
export class DesktopMirror {
  attachReply: () => unknown = () => ATTACH_REPLY;
  private sent = 0;
  /** Each attach's session and stream callback, in order. */
  private readonly streams: { id: number; callback: number }[] = [];

  constructor(
    private readonly ipc: DesktopIpc,
    other: IpcAnswer = refuse,
  ) {
    ipc.answer = (cmd, args) => {
      if (cmd !== "remote_pty_attach") return other(cmd, args);
      const a = args as { id: number; onData: string };
      this.streams.push({
        id: a.id,
        callback: Number(a.onData.slice(CHANNEL_PREFIX.length)),
      });
      this.sent = 0;
      return this.attachReply();
    };
  }

  async connection(device = "iPhone"): Promise<RemoteConnection> {
    const { desktopSession } = await import(
      "@/modules/sidebar/lib/desktopSession"
    );
    return desktopSession(device).connection;
  }

  /** Each desktop session this phone attached, in order. */
  attaches(): number[] {
    return this.streams.map((s) => s.id);
  }

  /** What this phone typed into the desktop, write by write. */
  typed(): string[] {
    return this.ipc
      .argsOf("pty_write")
      .map((b) => new TextDecoder().decode(b as Uint8Array));
  }

  /** The stream of the latest attach; its messages are numbered from 0. */
  private stream(): number {
    const last = this.streams[this.streams.length - 1];
    if (!last) throw new Error("nothing has attached yet");
    return last.callback;
  }

  /** One frame of the attached session's stream, as the desktop sends it. */
  send(frame: ServerFrame): void {
    const id = this.stream();
    const message =
      frame.kind === "output"
        ? frame.data.slice().buffer
        : frame.kind === "size"
          ? { size: { cols: frame.cols, rows: frame.rows } }
          : frame.kind === "replay-begin"
            ? { replay: "begin", truncated: frame.truncated }
            : frame.kind === "replay-end"
              ? { replay: "end" }
              : frame;
    internals().runCallback(id, { message, index: this.sent++ });
  }

  /** The desktop ending the attached session's stream. */
  end(): void {
    const id = this.stream();
    internals().runCallback(id, { end: true, index: this.sent++ });
  }
}

/**
 * The real pane for `props.leafId`, inside the real theme, as the app renders
 * it. Loaded when called, so a test installs its boundaries first.
 */
export async function renderPane(props: {
  leafId: number;
  visible?: boolean;
  remote?: RemoteTarget;
}) {
  const [{ createElement }, { render }, { ThemeProvider }, { TerminalPane }] =
    await Promise.all([
      import("react"),
      import("@testing-library/react"),
      import("@/modules/theme"),
      import("./TerminalPane"),
    ]);
  return render(
    createElement(
      ThemeProvider,
      null,
      createElement(TerminalPane, { visible: true, ...props }),
    ),
  );
}

/**
 * A desktop that knows no installed font: `installed_font_family` refuses as
 * the host's lookup does (src-tauri/src/modules/fonts.rs); every other command
 * answers null.
 */
export const knowsNoFont: IpcAnswer = (cmd, args) => {
  if (cmd === "installed_font_family") {
    throw { kind: "not_installed", family: (args as { name: string }).name };
  }
  return null;
};

/** Every ResizeObserver the page made, live or disconnected, in order. */
const observers: RecordingResizeObserver[] = [];

/** jsdom lays nothing out, so nothing ever resizes: a test says when it did. */
class RecordingResizeObserver {
  readonly targets = new Set<Element>();
  constructor(private readonly callback: ResizeObserverCallback) {
    observers.push(this);
  }
  observe(target: Element): void {
    this.targets.add(target);
  }
  unobserve(target: Element): void {
    this.targets.delete(target);
  }
  disconnect(): void {
    this.targets.clear();
  }
  fire(target: Element): void {
    if (!this.targets.has(target)) return;
    this.callback(
      [{ target } as ResizeObserverEntry],
      this as unknown as ResizeObserver,
    );
  }
}

/** The browser saying `target` changed size, to everything observing it. */
export function resized(target: Element): void {
  for (const o of [...observers]) o.fire(target);
}

/**
 * jsdom has no ResizeObserver or matchMedia, and xterm's `open()` reaches for
 * both; nor a font set, which a terminal waits on before its first draw. The
 * observer records what it watches, for `resized` to fire; the font set has
 * every face it is asked for already loaded.
 */
export function installTerminalHost(): void {
  if (!("fonts" in document)) {
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: {
        ready: Promise.resolve(),
        load: async () => [],
        add() {},
      },
    });
  }
  globalThis.ResizeObserver =
    RecordingResizeObserver as unknown as typeof ResizeObserver;
  window.matchMedia ??= (() => ({
    matches: false,
    addListener() {},
    removeListener() {},
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
}

/**
 * xterm's WebGL renderer: jsdom has no WebGL, so the terminal draws with its
 * DOM renderer, as it does wherever WebGL is refused.
 */
export class WebglAddon {
  activate(): void {}
  dispose(): void {}
  onContextLoss(): { dispose(): void } {
    return { dispose() {} };
  }
}

/** The OS the Tauri OS plugin reports, as the webview's injected globals carry it. */
export function setOsPlatform(os: "macos" | "windows" | "linux" | "ios"): void {
  (
    window as unknown as { __TAURI_OS_PLUGIN_INTERNALS__: unknown }
  ).__TAURI_OS_PLUGIN_INTERNALS__ = { platform: os };
}

const keyHandlers = new WeakMap<Terminal, (e: KeyboardEvent) => boolean>();
let watchingKeys = false;

/**
 * The custom key handler the app attached to each real xterm, kept as it is
 * attached so a test can hand it a key the way xterm does. Call before the
 * terminals are made.
 */
export function recordKeyHandlers(): void {
  if (watchingKeys) return;
  watchingKeys = true;
  const attach = Terminal.prototype.attachCustomKeyEventHandler;
  Terminal.prototype.attachCustomKeyEventHandler = function (
    this: Terminal,
    handler: (e: KeyboardEvent) => boolean,
  ) {
    keyHandlers.set(this, handler);
    attach.call(this, handler);
  };
}

export function keyHandlerOf(term: Terminal): (e: KeyboardEvent) => boolean {
  const handler = keyHandlers.get(term);
  if (!handler) throw new Error("no key handler recorded for this terminal");
  return handler;
}

const logs = new WeakMap<Terminal, string[]>();
const sentBy = new WeakMap<Terminal, string[]>();

/**
 * Everything `term` sent as if typed since it opened: a person's keys and
 * xterm's own answers to the queries it parsed. Kept by `recordTerminals`.
 */
export function terminalSent(term: Terminal): string[] {
  return sentBy.get(term) ?? [];
}
let recordingTerminals = false;

function logOf(term: Terminal): string[] {
  let log = logs.get(term);
  if (!log) {
    log = [];
    logs.set(term, log);
  }
  return log;
}

/**
 * Keeps, for every real xterm made after this call, what was done to its
 * screen in the order it took effect: each write once xterm has PARSED it
 * (`write:<text>`), and each reset, clear and size change at once, as xterm
 * applies them. A write queued behind unparsed output lands after it; a reset
 * done outside the queue lands before it.
 */
export function recordTerminals(): void {
  if (recordingTerminals) return;
  recordingTerminals = true;
  const proto = Terminal.prototype;
  const { open, write, reset, clear, resize } = proto;
  const decoder = new TextDecoder();
  proto.open = function (this: Terminal, parent: HTMLElement) {
    open.call(this, parent);
    const sent: string[] = [];
    sentBy.set(this, sent);
    this.onData((d) => sent.push(d));
  };
  proto.write = function (
    this: Terminal,
    data: string | Uint8Array,
    callback?: () => void,
  ) {
    write.call(this, data, () => {
      const text = typeof data === "string" ? data : decoder.decode(data);
      if (text.length > 0) logOf(this).push(`write:${text}`);
      callback?.();
    });
  };
  proto.reset = function (this: Terminal) {
    logOf(this).push("reset");
    reset.call(this);
  };
  proto.clear = function (this: Terminal) {
    logOf(this).push("clear");
    clear.call(this);
  };
  proto.resize = function (this: Terminal, cols: number, rows: number) {
    if (cols !== this.cols || rows !== this.rows) {
      logOf(this).push(`resize:${cols}x${rows}`);
    }
    resize.call(this, cols, rows);
  };
}

let proposal: ReturnType<typeof vi.spyOn> | null = null;

/**
 * The grid xterm's FitAddon measures for its container. jsdom lays nothing
 * out, so it measures nothing until a test says what the layout gives; null
 * goes back to that.
 */
export function fitMeasures(grid: { cols: number; rows: number } | null): void {
  proposal ??= vi.spyOn(FitAddon.prototype, "proposeDimensions");
  if (grid === null) proposal.mockReturnValue(undefined);
  else proposal.mockReturnValue({ ...grid });
}

/** What `recordTerminals` kept for `term`; clear it with `.length = 0`. */
export function terminalEvents(term: Terminal): string[] {
  return logOf(term);
}

type Cell = { width: number; height: number };
let cellAt: ((fontSize: number) => Cell) | null = null;
let laidOut = false;

/**
 * jsdom lays nothing out, so xterm measures a 0x0 cell and a pane measures no
 * row. This lays the terminal's text out as a page would draw a face whose
 * every glyph is `cell` CSS px, or `cell(fontSize)` for a face that scales:
 * xterm's own measure and the app's page measure (`charMeasure.ts`) both read
 * it. A new cell is read at the next measure. Only the measuring elements are
 * laid out; every other element keeps jsdom's zero.
 */
export function layOutCells(cell: Cell | ((fontSize: number) => Cell)): void {
  cellAt = typeof cell === "function" ? cell : () => ({ ...cell });
  if (laidOut) return;
  laidOut = true;
  const proto = HTMLElement.prototype;
  const cellOf = (el: HTMLElement): Cell | null => {
    if (cellAt === null) return null;
    const measuring =
      el.classList.contains("xterm-char-measure-element") ||
      el.hasAttribute("data-hylla-char-measure");
    return measuring ? cellAt(Number.parseFloat(el.style.fontSize)) : null;
  };
  const width = Object.getOwnPropertyDescriptor(proto, "offsetWidth");
  const height = Object.getOwnPropertyDescriptor(proto, "offsetHeight");
  Object.defineProperty(proto, "offsetWidth", {
    configurable: true,
    get(this: HTMLElement) {
      const cell = cellOf(this);
      return cell ? cell.width * 32 : (width?.get?.call(this) ?? 0);
    },
  });
  Object.defineProperty(proto, "offsetHeight", {
    configurable: true,
    get(this: HTMLElement) {
      const cell = cellOf(this);
      return cell ? cell.height : (height?.get?.call(this) ?? 0);
    },
  });
  const rect = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element) {
    const cell = this instanceof HTMLElement ? cellOf(this) : null;
    if (cell) return new DOMRect(0, 0, cell.width * 32, cell.height);
    return rect.call(this);
  };
}

/**
 * The cell xterm's WebGL renderer draws `term` at, which jsdom cannot run: the
 * glyph as measured, its advance floored and its line raised to whole device
 * pixels at `dpr` (`WebglRenderer._updateDimensions`). The app draws with that
 * renderer, and a mirror sizes its font from the cell it draws.
 */
export function drawnWithWebgl(term: Terminal, dpr: number): void {
  const core = (
    term as unknown as {
      _core: {
        _renderService: object;
        _charSizeService: { width: number; height: number };
      };
    }
  )._core;
  const glyph = core._charSizeService;
  Object.defineProperty(core._renderService, "dimensions", {
    configurable: true,
    get() {
      const o = term.options;
      const charW = Math.floor(glyph.width * dpr);
      const charH = Math.ceil(glyph.height * dpr);
      const cellW = charW + Math.round(o.letterSpacing ?? 0);
      const cellH = Math.floor(charH * (o.lineHeight ?? 1));
      return {
        device: {
          char: { width: charW, height: charH, left: 0, top: 0 },
          cell: { width: cellW, height: cellH },
          canvas: { width: cellW * term.cols, height: cellH * term.rows },
        },
        css: {
          canvas: {
            width: (cellW * term.cols) / dpr,
            height: (cellH * term.rows) / dpr,
          },
          cell: { width: cellW / dpr, height: cellH / dpr },
        },
      };
    },
  });
}

/** Has `term` measure its cell again, as a new font or a layout change does. */
export function remeasure(term: Terminal): void {
  (
    term as unknown as { _core: { _charSizeService: { measure(): void } } }
  )._core._charSizeService.measure();
}

/** Resolves once xterm has parsed everything written to `term` so far. */
export function parsed(term: Terminal): Promise<void> {
  return new Promise((resolve) => term.write("", resolve));
}

/** Every line of `term`'s active buffer, scrollback included, right-trimmed. */
export function bufferText(term: Terminal): string {
  const buffer = term.buffer.active;
  const lines: string[] = [];
  for (let i = 0; i < buffer.length; i++) {
    lines.push(buffer.getLine(i)?.translateToString(true) ?? "");
  }
  while (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  return lines.join("\n");
}

/** What the pool asks of the session for a leaf, recorded; `over` replaces any part. */
export function slotAdapter(over: Partial<SlotAdapter> = {}): SlotAdapter {
  return {
    resolveLeaf: () => ({
      writeToPty() {},
      inputRefusal: () => null,
      resizePty() {},
      kickPty() {},
    }),
    evictLeaf() {},
    isLeafFocused: () => false,
    isLeafBlocks: () => false,
    isLeafBusy: () => false,
    isLeafVisible: () => true,
    storeSnapshot() {},
    ...over,
  };
}

/** A leaf with no history coming on screen in a detached container. */
export function slotParams(
  leafId: number,
  over: Partial<AcquireParams> = {},
): AcquireParams {
  return {
    leafId,
    container: document.createElement("div"),
    snapshot: null,
    altScreen: false,
    drainRing: () => {},
    shellExited: false,
    searchQuery: null,
    cols: 80,
    rows: 24,
    ownsSize: true,
    registerOsc: () => [],
    onSearchReady: () => {},
    ...over,
  };
}
