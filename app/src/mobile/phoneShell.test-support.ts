/**
 * The phone shell as the webview sees it, for `mockIPC`. Everything a phone
 * spec answers at the IPC boundary lives here, once:
 *
 * - `tauri-plugin-store`, over in-memory files: `load` reads a file into that
 *   load's own memory, `set` and `delete` change only the memory, and only
 *   `save` writes it back, as the plugin does with autoSave off.
 * - The shell's native link and lock, through the `FakeNativeLink` a spec
 *   holds (`mobile/src-tauri/src/link_commands.rs`, `phone_lock.rs`).
 * - Whatever else a spec answers first, through `answer`.
 *
 * Each native command answered here has its real-backend tier in
 * `mobile/src-tauri`: the command's own tests, and
 * `every_command_the_webview_calls_is_registered` in `lib.rs`.
 */

import type { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { vi } from "vitest";

export type ShellCall = { cmd: string; args: unknown };

export type PhoneShellOptions = {
  /** Each store file's saved contents, by file name, read and written in place. */
  files?: Record<string, Record<string, unknown>>;
  /** The native link: a `FakeNativeLink`, or one bridged to the real desktop. */
  link?: Pick<FakeNativeLink, "handle">;
  /** Answers a command before the store and the link; `undefined` passes it on. */
  answer?: (cmd: string, args: unknown) => unknown;
  /**
   * The shell's own platform plugins (window, app, clipboard...) answer null
   * rather than failing the spec. For a spec mounting the whole app, whose
   * subject is not those plugins.
   */
  platformAnswersNull?: boolean;
  /** Tauri's own event plugin, so `listen` and `emit` reach each other. */
  events?: boolean;
  /** How long the shell takes to answer `cmd`, as a native call over a radio does. */
  delayMs?: (cmd: string) => number;
  /** Holds `cmd` until the promise it returns settles; `undefined` holds nothing. */
  hold?: (cmd: string, args: unknown) => Promise<void> | undefined;
};

/** The file the phone keeps its own declarations in (`phoneStore`). */
export const PHONE_STORE = "hylla-mobile.json";

/**
 * Which file each store resource id names. A resource lives as long as the
 * page, and a module-level store the page loaded keeps its id across the
 * specs of one file, so the ids outlive one installed shell.
 */
const resourcePaths = new Map<number, string>();
let nextRid = 1;

/** Installs the shell; returns every command the webview sent it, in order. */
export function mockPhoneShell(opts: PhoneShellOptions = {}): ShellCall[] {
  const calls: ShellCall[] = [];
  const files = opts.files ?? {};
  const loads = new Map<
    number,
    { path: string; memory: Record<string, unknown> }
  >();
  const loaded = (rid: number, path: string) => {
    const held = { path, memory: structuredClone(files[path] ?? {}) };
    loads.set(rid, held);
    return held;
  };
  const store = (cmd: string, args: unknown): unknown => {
    const a = (args ?? {}) as {
      path?: string;
      rid?: number;
      key?: string;
      value?: unknown;
    };
    if (cmd === "plugin:store|load") {
      const rid = nextRid++;
      resourcePaths.set(rid, a.path ?? "");
      loaded(rid, a.path ?? "");
      return rid;
    }
    const rid = a.rid ?? -1;
    const path = resourcePaths.get(rid);
    if (path === undefined) {
      throw new Error(
        `${cmd} names store resource ${rid}, which was never loaded`,
      );
    }
    const held = loads.get(rid) ?? loaded(rid, path);
    const { memory } = held;
    const key = a.key ?? "";
    switch (cmd) {
      case "plugin:store|get":
        return key in memory ? [memory[key], true] : [null, false];
      case "plugin:store|has":
        return key in memory;
      case "plugin:store|set":
        memory[key] = a.value;
        return null;
      case "plugin:store|delete": {
        const had = key in memory;
        delete memory[key];
        return had;
      }
      case "plugin:store|entries":
        return Object.entries(memory);
      case "plugin:store|keys":
        return Object.keys(memory);
      case "plugin:store|values":
        return Object.values(memory);
      case "plugin:store|length":
        return Object.keys(memory).length;
      case "plugin:store|clear":
        for (const k of Object.keys(memory)) delete memory[k];
        return null;
      case "plugin:store|save": {
        const disk = files[held.path] ?? {};
        for (const k of Object.keys(disk)) delete disk[k];
        Object.assign(disk, structuredClone(memory));
        files[held.path] = disk;
        return null;
      }
      default:
        throw new Error(`the store stand-in does not answer ${cmd}`);
    }
  };
  mockIPC(
    async (cmd, args) => {
      calls.push({ cmd, args });
      const delay = opts.delayMs?.(cmd) ?? 0;
      if (delay > 0) await new Promise((r) => setTimeout(r, delay));
      await opts.hold?.(cmd, args);
      const answered = opts.answer?.(cmd, args);
      if (answered !== undefined) return answered;
      if (cmd.startsWith("plugin:store|")) return store(cmd, args);
      const linked = opts.link?.handle(cmd, args);
      if (linked !== undefined) return linked;
      if (opts.platformAnswersNull && cmd.startsWith("plugin:")) return null;
      throw new Error(`unanswered IPC command: ${cmd}`);
    },
    { shouldMockEvents: opts.events ?? false },
  );
  if (opts.events) mockWindows("main");
  return calls;
}

/**
 * The browser APIs jsdom leaves out and the phone's screens read, standing in
 * as WKWebView provides them: storage, media queries, scrolling, fonts and
 * resize observation. Undone by `vi.unstubAllGlobals`.
 */
export function stubBrowserGaps(): void {
  vi.stubGlobal("localStorage", new MemoryStorage());
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener() {},
    removeEventListener() {},
    addListener() {},
    removeListener() {},
    dispatchEvent: () => false,
  }));
  Element.prototype.scrollIntoView ??= () => {};
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: {
      ready: Promise.resolve(),
      load: async () => [],
      check: () => true,
      add() {},
      addEventListener() {},
      removeEventListener() {},
    },
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
}

/** Node's own flag-gated `localStorage` global shadows jsdom's with undefined. */
class MemoryStorage implements Storage {
  readonly #items = new Map<string, string>();
  get length() {
    return this.#items.size;
  }
  clear() {
    this.#items.clear();
  }
  getItem(key: string) {
    return this.#items.get(key) ?? null;
  }
  key(index: number) {
    return [...this.#items.keys()][index] ?? null;
  }
  removeItem(key: string) {
    this.#items.delete(key);
  }
  setItem(key: string, value: string) {
    this.#items.set(key, String(value));
  }
}
