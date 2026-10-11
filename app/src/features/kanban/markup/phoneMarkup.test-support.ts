/**
 * The phone's markup commands as the webview sees them, for Tauri's
 * `mockIPC`: the store `mobile/src-tauri/src/markup.rs` keeps, answered in
 * each command's own reply shape and refused in its own words. What Apple's
 * viewer saves is the test's to say, as the person's markup is.
 *
 * Held to the real commands by `phoneMarkupContract.test-support.ts`: the
 * same run is made here (`phoneMarkupContract.test.ts`) and against the real
 * commands (`mobile/src-tauri/src/markup_contract.rs`), so a test that relies
 * on an answer here relies on the phone's, opening a file included: there a
 * stand-in for Apple's viewer stays open until the run closes it. Apple's
 * viewer itself is driven on a simulator in the lane's check.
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

/** Rust's `{:?}` of a string, as the phone's refusals quote one. */
function quoted(s: string): string {
  return JSON.stringify(s);
}

/** The phone's `check_id`: a lowercase UUID, so no id names a path. */
function checkId(id: string): void {
  if (!ID.test(id)) throw `${quoted(id)} is not a markup id`;
}

/** The phone's `check_name`: one plain, visible file name. */
function checkName(name: string): void {
  const bad =
    name === "" ||
    name === "." ||
    name === ".." ||
    name.startsWith(".") ||
    /[/\\\0]/.test(name);
  if (bad) throw `${quoted(name)} is not a plain file name`;
}

export class FakePhoneMarkup {
  readonly kept = new Map<string, Kept>();
  /** Every command the webview sent, in order. */
  readonly sent: string[] = [];
  /** What the person saves each time the viewer opens; nothing by default. */
  viewer: (fileName: string) => ViewerSave[] = () => [];
  /**
   * The person saves {@link viewer}'s copies and closes the viewer at once.
   * Off, the viewer stays open until `test_viewer_closes`, as the contract
   * run holds the real one open.
   */
  closesItself = true;
  /** The markup whose viewer is open now. */
  private open: string | null = null;
  /** Closes the open viewer, answering its `markup_open`. */
  private closing: (() => void) | null = null;

  private view(id: string): PhoneMarkup {
    const k = this.kept.get(id);
    if (k === undefined) throw `could not read markup ${id}: not kept`;
    return structuredClone(k.markup);
  }

  /** What the viewer does when the person saves: a copy beside the others. */
  private saves(id: string, save: ViewerSave): void {
    const k = this.kept.get(id);
    if (k === undefined) throw `could not write markup ${id}: not kept`;
    if (!k.bytes.has(save.name)) {
      k.markup.copies.push({ name: save.name, size: save.bytes.byteLength });
    } else {
      const copy = k.markup.copies.find((c) => c.name === save.name);
      if (copy !== undefined) copy.size = save.bytes.byteLength;
    }
    k.bytes.set(save.name, save.bytes);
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
        if (header === undefined) {
          throw "markup_stage is missing its hylla-markup header";
        }
        const head = JSON.parse(header) as Omit<PhoneMarkup, "copies">;
        checkName(head.file_name);
        for (const field of [
          "card_id",
          "attachment_id",
          "media_type",
        ] as const) {
          if (head[field].trim() === "") throw `${field} must not be blank`;
        }
        checkId(head.id);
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
        checkId(id);
        const k = this.kept.get(id);
        if (k === undefined) throw `could not read markup ${id}: not kept`;
        if (this.open !== null) throw "A file is already open for markup.";
        this.open = id;
        if (this.closesItself) {
          for (const save of this.viewer(k.markup.file_name)) {
            this.saves(id, save);
          }
          this.open = null;
          return this.view(id);
        }
        return new Promise<PhoneMarkup>((resolve, reject) => {
          this.closing = () => {
            this.open = null;
            try {
              resolve(this.view(id));
            } catch (e) {
              reject(e);
            }
          };
        });
      }
      case "test_viewer_shown": {
        if (this.open === null) throw "the viewer was never shown";
        return null;
      }
      case "test_viewer_closes": {
        const closing = this.closing;
        this.closing = null;
        closing?.();
        return null;
      }
      case "test_viewer_saves": {
        const id = String(a.id);
        checkId(id);
        this.saves(id, {
          name: String(a.name),
          bytes: new Uint8Array(a.bytes as number[]),
        });
        return null;
      }
      case "markup_pending": {
        this.sent.push(cmd);
        // The file open in the viewer now is neither offered nor forgotten.
        for (const [id, k] of this.kept) {
          if (id !== this.open && k.markup.copies.length === 0) {
            this.kept.delete(id);
          }
        }
        return [...this.kept.keys()]
          .filter((id) => id !== this.open)
          .map((id) => this.view(id));
      }
      case "markup_read": {
        this.sent.push(cmd);
        const id = String(a.id);
        const name = String(a.name);
        checkName(name);
        checkId(id);
        const bytes = this.kept.get(id)?.bytes.get(name);
        if (bytes === undefined) throw `could not read ${id}/copies/${name}`;
        return bytes.slice().buffer;
      }
      case "markup_discard": {
        this.sent.push(cmd);
        const id = String(a.id);
        checkId(id);
        this.kept.delete(id);
        return null;
      }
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
