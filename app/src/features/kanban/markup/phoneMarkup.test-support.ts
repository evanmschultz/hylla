/**
 * The phone's markup commands as the webview sees them, for Tauri's
 * `mockIPC`: the store `mobile/src-tauri/src/markup.rs` keeps, answered in
 * each command's own reply shape. What Apple's viewer saves is the test's to
 * say, as the person's markup is.
 *
 * Its Rust tests hold the store's own rules; the real viewer is driven on a
 * simulator in the lane's check, which is where this fake's answers are
 * compared with the real thing.
 */

import type { PhoneMarkup } from "./phoneMarkup";

/** One copy the viewer saves: its name and bytes. */
export interface ViewerSave {
  name: string;
  bytes: Uint8Array;
}

interface Kept {
  markup: PhoneMarkup;
  original: Uint8Array;
  bytes: Map<string, Uint8Array>;
}

const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

export class FakePhoneMarkup {
  readonly kept = new Map<string, Kept>();
  /** Every command the webview sent, in order. */
  readonly sent: string[] = [];
  /** What the person saves each time the viewer opens; nothing by default. */
  viewer: (fileName: string) => ViewerSave[] = () => [];

  private view(id: string): PhoneMarkup {
    const k = this.kept.get(id);
    if (k === undefined) throw `markup ${id} is not kept`;
    return structuredClone(k.markup);
  }

  /** Keeps a markup as a kill would have left it, copies and all. */
  leave(markup: PhoneMarkup, copies: ViewerSave[]): void {
    this.kept.set(markup.id, {
      markup: {
        ...markup,
        copies: copies.map((c) => ({ name: c.name, size: c.bytes.byteLength })),
      },
      original: new Uint8Array(),
      bytes: new Map(copies.map((c) => [c.name, c.bytes])),
    });
  }

  handle(
    cmd: string,
    args: unknown,
    options?: { headers?: Record<string, string> },
  ): unknown {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "markup_stage": {
        this.sent.push(cmd);
        const header = options?.headers?.["hylla-markup"];
        if (header === undefined) throw "markup_stage is missing its header";
        const head = JSON.parse(header) as Omit<PhoneMarkup, "copies">;
        if (!ID.test(head.id)) throw `${head.id} is not a markup id`;
        if (this.kept.has(head.id)) throw `markup ${head.id} is already kept`;
        this.kept.set(head.id, {
          markup: { ...head, copies: [] },
          original: new Uint8Array(args as Uint8Array),
          bytes: new Map(),
        });
        return this.view(head.id);
      }
      case "markup_open": {
        this.sent.push(cmd);
        const id = String(a.id);
        const k = this.kept.get(id);
        if (k === undefined) throw `markup ${id} is not kept`;
        for (const save of this.viewer(k.markup.file_name)) {
          k.bytes.set(save.name, save.bytes);
          k.markup.copies.push({
            name: save.name,
            size: save.bytes.byteLength,
          });
        }
        return this.view(id);
      }
      case "markup_pending": {
        this.sent.push(cmd);
        for (const [id, k] of this.kept) {
          if (k.markup.copies.length === 0) this.kept.delete(id);
        }
        return [...this.kept.keys()].map((id) => this.view(id));
      }
      case "markup_read": {
        this.sent.push(cmd);
        const bytes = this.kept.get(String(a.id))?.bytes.get(String(a.name));
        if (bytes === undefined) throw `no copy ${String(a.name)}`;
        return bytes.slice().buffer;
      }
      case "markup_discard":
        this.sent.push(cmd);
        this.kept.delete(String(a.id));
        return null;
      default:
        return undefined;
    }
  }

  /** The original the phone kept for markup `id`. */
  original(id: string): Uint8Array | undefined {
    return this.kept.get(id)?.original;
  }
}

/**
 * Answers `fake`'s commands at the Tauri boundary, in front of the `mockIPC`
 * already installed, which answers every other command: `markup_stage`
 * carries its header in the options that mock drops.
 */
export function answerPhoneMarkup(fake: FakePhoneMarkup): void {
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown, options?: unknown) => unknown;
      };
    }
  ).__TAURI_INTERNALS__;
  const behind = internals.invoke;
  internals.invoke = async (cmd, args, options) => {
    const answer = fake.handle(
      cmd,
      args,
      options as { headers?: Record<string, string> },
    );
    return answer !== undefined ? answer : behind(cmd, args, options);
  };
}
