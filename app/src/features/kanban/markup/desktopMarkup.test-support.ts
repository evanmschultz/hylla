/**
 * The desktop's markup commands as the webview sees them, for Tauri's
 * `mockIPC`: one project's attachments folder, the card's files in it, the
 * copies saved there for Preview, and comments that link them, answered in
 * each command's own reply shape and refused in the desktop's own words.
 * What Preview saves is the test's to say, as the person's markup is.
 *
 * The real-app tier (`tests/real-app/markup.test.ts`) makes the same calls on
 * a real desktop app and compares what comes back, so a test that relies on
 * an answer here relies on the desktop's. The gate runs that tier through
 * `real_app_files` in `src-tauri/tests`.
 */

import { createHash } from "node:crypto";
import {
  mediaType,
  numbered,
} from "@/features/attachments/attachmentBoundary.test-support";
import type { SavedAttachment } from "@/lib/hylla";

/** A file on the card, as the desktop holds it. */
export interface CardFile {
  attachment_id: string;
  file_name: string;
  bytes: Uint8Array;
}

/** A refusal as a desktop command rejects with it. */
type Refusal = { error: string; detail?: string };

/** The name a marked copy is saved under: `<name>-markup` (DL-585 item 5). */
export function markupName(fileName: string): string {
  const dot = fileName.lastIndexOf(".");
  return dot > 0
    ? `${fileName.slice(0, dot)}-markup${fileName.slice(dot)}`
    : `${fileName}-markup`;
}

export class FakeMarkupDesktop {
  /** Every file in the attachments folder, by path, as it is on disk now. */
  readonly disk = new Map<string, Uint8Array>();
  /** Every path handed to Preview, in order. */
  readonly opened: string[] = [];
  /** Every comment written, in order. */
  readonly comments: Record<string, unknown>[] = [];
  /** The copies saved for each comment, by its key. */
  private readonly forSend = new Map<string, string[]>();
  private readonly files = new Map<string, CardFile>();

  /**
   * @param folder the project's attachments folder; the card's files are in
   *   it and copies are saved there.
   * @param open the folder open in the app that holds it.
   */
  constructor(
    readonly folder: string,
    files: CardFile[],
    readonly open: string = folder,
  ) {
    for (const f of files) {
      this.files.set(f.attachment_id, f);
      this.disk.set(`${folder}/${f.file_name}`, f.bytes);
    }
  }

  private now(path: string): SavedAttachment {
    const bytes = this.disk.get(path);
    if (bytes === undefined) {
      throw {
        error: "Hylla could not read the marked copy.",
        detail: `cannot attach ${path}: no file exists there`,
      } satisfies Refusal;
    }
    const fileName = path.slice(path.lastIndexOf("/") + 1);
    return {
      path,
      file_name: fileName,
      size: bytes.byteLength,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      media_type: mediaType(fileName, bytes),
    };
  }

  private inside(path: string): void {
    if (!path.startsWith(`${this.open}/`)) {
      throw {
        error: "That file is outside the folders open in Hylla.",
        detail: `File: ${path}`,
      } satisfies Refusal;
    }
  }

  /** What `hylla_markup_copy` answers: a copy beside the card's file. */
  copy(attachmentId: string, send: string): SavedAttachment {
    const original = this.files.get(attachmentId);
    if (original === undefined) {
      throw {
        error: "This file is no longer on the board.",
        detail: `Id: ${attachmentId}`,
      } satisfies Refusal;
    }
    const name = markupName(original.file_name);
    const same = (this.forSend.get(send) ?? []).find((path) => {
      const bytes = this.disk.get(path);
      return (
        bytes !== undefined &&
        Buffer.from(bytes).equals(Buffer.from(original.bytes))
      );
    });
    if (same !== undefined) return this.now(same);
    let n = 1;
    while (this.disk.has(`${this.folder}/${numbered(name, n)}`)) n += 1;
    const path = `${this.folder}/${numbered(name, n)}`;
    this.disk.set(path, original.bytes.slice());
    this.forSend.set(send, [...(this.forSend.get(send) ?? []), path]);
    return this.now(path);
  }

  /** What Preview does when the person saves. */
  saveInPreview(path: string, bytes: Uint8Array): void {
    this.disk.set(path, bytes);
  }

  /** What `hylla_markup_copy_now` answers. */
  copyNow(path: string): SavedAttachment {
    this.inside(path);
    return this.now(path);
  }

  /** What `hylla_markup_open_elsewhere` answers. */
  openElsewhere(path: string): null {
    this.inside(path);
    this.opened.push(path);
    return null;
  }

  /**
   * What `hylla_card_comment` answers for a comment with marked copies: the
   * comment's id under the card's own prefix, and every copy saved for it
   * that it does not link removed.
   */
  comment(request: Record<string, unknown>): unknown {
    const cardId = String(request.card_id);
    const key = String(request.key);
    const markups = (request.markups ?? []) as { path: string }[];
    const attachments = (request.attachments ?? []) as string[];
    for (const path of [...markups.map((m) => m.path), ...attachments]) {
      this.inside(path);
    }
    this.comments.push(request);
    const linked = new Set(markups.map((m) => m.path));
    for (const path of this.forSend.get(key) ?? []) {
      if (!linked.has(path)) this.disk.delete(path);
    }
    this.forSend.delete(key);
    return {
      node_id: cardId.replace(/\/card\/[^/]+$/, `/comment/${key}`),
      card_id: cardId,
      attached: markups.length + attachments.length,
    };
  }

  /** The answer for a markup command; `undefined` for any other command. */
  handle(cmd: string, args: unknown): unknown {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "hylla_markup_copy":
        return this.copy(String(a.attachmentId), String(a.send));
      case "hylla_markup_copy_now":
        return this.copyNow(String(a.path));
      case "hylla_markup_open_elsewhere":
        return this.openElsewhere(String(a.path));
      case "hylla_card_comment":
        return this.comment(a.request as Record<string, unknown>);
      default:
        return undefined;
    }
  }
}
