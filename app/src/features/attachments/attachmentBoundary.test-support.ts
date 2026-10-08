/**
 * The desktop's attachment commands as the webview sees them, for Tauri's
 * `mockIPC`: one project, the folder chosen for its new files, and the files
 * saved, answered in each command's own reply shape and refused in the
 * desktop's own words.
 *
 * The real-app tier (`tests/real-app/attachments.test.ts`) makes the same
 * calls on a real desktop app and compares what comes back, so a test that
 * relies on an answer here relies on the desktop's. The gate runs that tier
 * through `real_app_files` in `src-tauri/tests`.
 */

import { createHash } from "node:crypto";
import type { AttachmentPlace, SavedAttachment } from "@/lib/hylla";

/**
 * Where a project's new files go when nothing else is chosen: the shipped
 * declaration (`crates/hylla-settings/seed/attachment_folders.json`).
 */
export const DEFAULT_FOLDER = ".hylla/attachments";

/**
 * The largest file a save takes when nothing else is set: the shipped
 * declaration (`crates/hylla-settings/seed/attachment_limits.json`).
 */
export const DEFAULT_MAX_BYTES = 26_214_400;

/** A byte count as the desktop words it (`plain_size` in hylla-work). */
function plainSize(bytes: number): string {
  const KIB = 1024;
  const MIB = KIB * 1024;
  const GIB = MIB * 1024;
  if (bytes < KIB) return `${bytes} B`;
  if (bytes < MIB) return `${(bytes / KIB).toFixed(1)} KB`;
  if (bytes < GIB) return `${(bytes / MIB).toFixed(1)} MB`;
  return `${(bytes / GIB).toFixed(1)} GB`;
}

/** A refusal as a desktop command rejects with it. */
export type Refusal = {
  error: string;
  detail?: string;
  choose_folder_for?: string;
};

/** The `x-hylla-part` header of one part, as the client writes it. */
type Part = {
  upload: string;
  dir: string;
  name: string;
  offset: number;
  total: number;
  /** The comment the file is saved for, when it is saved only for one. */
  send?: string;
};

const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/** What the bytes declare, as the desktop reads it off them. */
export function mediaType(name: string, bytes: Uint8Array): string {
  if (PNG.every((b, i) => bytes[i] === b)) return "image/png";
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return "application/octet-stream";
  }
  return /\.(md|markdown)$/i.test(name) ? "text/markdown" : "text/plain";
}

/** `name`, then `stem (2).ext` and on: an existing file is never replaced. */
export function numbered(name: string, n: number): string {
  if (n === 1) return name;
  const dot = name.lastIndexOf(".");
  return dot > 0
    ? `${name.slice(0, dot)} (${n})${name.slice(dot)}`
    : `${name} (${n})`;
}

/** `candidate` is `name` or a numbered form of it, as a save names a file. */
function namedAs(candidate: string, name: string): boolean {
  if (candidate === name) return true;
  const n = /^.* \((\d+)\)(\.[^.]*)?$/.exec(candidate)?.[1];
  return n !== undefined && numbered(name, Number(n)) === candidate;
}

export class FakeAttachments {
  /** Every file saved, in order. */
  readonly saved: SavedAttachment[] = [];
  /** Every part sent, in order, as its header named it. */
  readonly parts: Part[] = [];
  /** Every folder chosen, in order; `null` returns the project to the default. */
  readonly choices: (string | null)[] = [];
  /** The project's own choice: absent until one is made. */
  private chosen: string | undefined;
  /** The files saved for each comment, by its key. */
  private readonly forSend = new Map<string, SavedAttachment[]>();
  /** The declared size limit. */
  readonly maxBytes: number;

  /**
   * @param project the project's root, as the desktop names it (its real path).
   * @param inRepo whether the project is a git repository.
   * @param options a choice already recorded for the project, usable or not,
   *   and the declared size limit.
   */
  constructor(
    readonly project: string,
    readonly inRepo: boolean,
    options: { chosen?: string; maxBytes?: number } = {},
  ) {
    this.chosen = options.chosen;
    this.maxBytes = options.maxBytes ?? DEFAULT_MAX_BYTES;
  }

  /** The project's own `.hylla` folder: only a folder below it is used. */
  private usable(folder: string): boolean {
    return folder.startsWith(`${this.project}/.hylla/`);
  }

  /** What `hylla_attachment_place` answers for any folder in the project. */
  place(): AttachmentPlace {
    const own = `${this.project}/${DEFAULT_FOLDER}`;
    const folder =
      this.chosen !== undefined
        ? this.usable(this.chosen)
          ? this.chosen
          : null
        : this.inRepo
          ? own
          : null;
    return {
      project: this.project,
      in_repo: this.inRepo,
      folder,
      chosen: this.chosen !== undefined,
      choose_in: own,
    };
  }

  /** What `hylla_attachment_place_choose` answers, or rejects with. */
  choose(project: string, folder: string | null): AttachmentPlace {
    if (project !== this.project) {
      throw new Error(`the fake holds ${this.project}, not ${project}`);
    }
    if (folder !== null && !this.usable(folder)) {
      const reason = `it is not inside ${this.project}/.hylla`;
      throw {
        error: `Hylla will not save attachments there: ${reason}.`,
        detail: `Hylla never saves attachments in ${folder}: ${reason}`,
      } satisfies Refusal;
    }
    this.choices.push(folder);
    this.chosen = folder ?? undefined;
    return this.place();
  }

  /**
   * What one `hylla_attachment_save` part answers: the whole file in one
   * part saves it; a project with nowhere to put it is asked to choose.
   */
  save(
    part: Part,
    bytes: Uint8Array,
  ): { state: "saved"; saved: SavedAttachment } {
    this.parts.push(part);
    // Everything the desktop checks before a byte arrives, in its order:
    // where the file goes, then its size.
    const place = this.place();
    if (place.folder === null) {
      throw (
        place.chosen || place.in_repo
          ? {
              error:
                "Files go in this project's .hylla folder. Choose a folder there.",
              detail: `Project: ${this.project}`,
              choose_folder_for: this.project,
            }
          : {
              error:
                "This folder is not in a git repository. Choose a folder for its attachments.",
              detail: `Project: ${this.project}`,
              choose_folder_for: this.project,
            }
      ) satisfies Refusal;
    }
    if (part.total > this.maxBytes) {
      throw {
        error: `${part.name} is ${plainSize(part.total)}, over the ${plainSize(this.maxBytes)} limit. To add it, raise "Largest attachment" in Settings.`,
      } satisfies Refusal;
    }
    if (part.offset !== 0 || bytes.byteLength !== part.total) {
      throw new Error("the fake takes a file in one part");
    }
    const folder = place.folder;
    // The same file saved again for the same comment is the file already
    // saved: same folder, same name or a numbered form of it, same bytes.
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    const before = (this.forSend.get(part.send ?? "") ?? []).find(
      (s) =>
        s.path === `${folder}/${s.file_name}` &&
        s.sha256 === sha256 &&
        namedAs(s.file_name, part.name),
    );
    if (part.send !== undefined && before !== undefined) {
      return { state: "saved", saved: before };
    }
    const taken = (name: string) =>
      this.saved.some((s) => s.path === `${folder}/${name}`);
    let n = 1;
    while (taken(numbered(part.name, n))) n += 1;
    const fileName = numbered(part.name, n);
    const saved: SavedAttachment = {
      path: `${folder}/${fileName}`,
      file_name: fileName,
      size: bytes.byteLength,
      sha256,
      media_type: mediaType(fileName, bytes),
    };
    this.saved.push(saved);
    if (part.send !== undefined) {
      this.forSend.set(part.send, [
        ...(this.forSend.get(part.send) ?? []),
        saved,
      ]);
    }
    return { state: "saved", saved };
  }

  /**
   * The answer for an attachment command, called with `invoke`'s own three
   * arguments; `undefined` for any other command.
   */
  handle(
    cmd: string,
    args: unknown,
    options?: { headers?: Record<string, string> },
  ): unknown {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "hylla_attachment_place":
        return this.place();
      case "hylla_attachment_place_choose":
        return this.choose(String(a.project), (a.folder as string) ?? null);
      case "hylla_attachment_save": {
        const header = options?.headers?.["x-hylla-part"];
        if (!header) throw new Error("a part with no x-hylla-part header");
        return this.save(JSON.parse(header) as Part, args as Uint8Array);
      }
      default:
        return undefined;
    }
  }
}

/**
 * Answers `fake`'s commands at the Tauri boundary, in front of the `mockIPC`
 * already installed, which answers every other command. In front of it
 * because its `invoke` drops the options a raw call carries its header in.
 */
export function answerAttachments(fake: FakeAttachments): void {
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown, options?: unknown) => unknown;
      };
    }
  ).__TAURI_INTERNALS__;
  const mocked = internals.invoke;
  internals.invoke = async (cmd, args, options) => {
    const answer = fake.handle(
      cmd,
      args,
      options as { headers?: Record<string, string> },
    );
    return answer !== undefined ? answer : mocked(cmd, args, options);
  };
}
