/**
 * The desktop's attachment commands as the webview sees them, for Tauri's
 * `mockIPC`: one project, the folder chosen for its new files, and the files
 * saved or copied in from this computer, answered in each command's own reply
 * shape and refused in the desktop's own words.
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

/** `BaseDirectory.Home`, as `homeDir()` names the folder it asks for. */
export const HOME_DIRECTORY = 21;

/** A refusal as a desktop command rejects with it. */
export type Refusal = {
  error: string;
  detail?: string;
  choose_folder_for?: string;
  open_folder?: string;
  choose_project?: boolean;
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
  /** The files saved for each comment, by its key, with their bytes. */
  private readonly forSend = new Map<
    string,
    { saved: SavedAttachment; bytes: Uint8Array }[]
  >();
  /** The declared size limit. */
  readonly maxBytes: number;
  /** The folders open in Hylla; every folder when absent. */
  open: string[] | undefined;
  /** The project the desktop has open, as `hylla_open_project` answers. */
  opened: string | null = null;
  /** Where the desktop was started, as `workspace_current_dir` answers. */
  readonly startedIn: string;
  /**
   * Folders the desktop refuses as no project, as it refuses the home folder
   * and its own data folder: their `.hylla` folder is one it never saves in.
   */
  readonly noProject: readonly string[];
  /**
   * Folders Hylla cannot write in, such as `/`: refused as a project
   * whoever names them.
   */
  readonly unwritable: readonly string[];
  /** The person's home folder, as the desktop names it (its real path). */
  readonly home: string | undefined;
  /** Every project opened, in order, and whether the person chose it. */
  readonly opens: { dir: string; chosen: boolean }[] = [];
  /** The project's folder has gone from the disk, moved or deleted. */
  gone = false;

  /**
   * @param project the project's root, as the desktop names it (its real path).
   * @param inRepo whether the project is a git repository.
   * @param options a choice already recorded for the project, usable or not,
   *   the declared size limit, the folders open in Hylla, where the desktop
   *   was started (the project when absent), folders refused as no project,
   *   folders Hylla cannot write in, and the home folder.
   */
  constructor(
    readonly project: string,
    readonly inRepo: boolean,
    options: {
      chosen?: string;
      maxBytes?: number;
      open?: string[];
      startedIn?: string;
      noProject?: string[];
      unwritable?: string[];
      home?: string;
    } = {},
  ) {
    this.chosen = options.chosen;
    this.maxBytes = options.maxBytes ?? DEFAULT_MAX_BYTES;
    this.open = options.open;
    this.startedIn = options.startedIn ?? project;
    this.noProject = options.noProject ?? [];
    this.unwritable = options.unwritable ?? [];
    this.home = options.home;
  }

  /**
   * The project `dir` is in, as the desktop finds it, or its refusal: a
   * folder refused as no project or one Hylla cannot write in, or the
   * project's folder gone. Any other folder is one this fake does not hold,
   * and a test that names one has a mistake in it: the desktop's answer
   * there is not the fake's to guess (outside a repository it is a project
   * of its own).
   */
  private projectOf(dir: string): string {
    if (this.noProject.includes(dir)) {
      throw {
        error:
          "That folder is not a project Hylla saves files in. Choose a project.",
        detail: `${dir} is not a project Hylla can save attachments in`,
        choose_project: true,
      } satisfies Refusal;
    }
    if (this.unwritable.includes(dir)) {
      throw {
        error:
          "Hylla cannot write in that folder, so it cannot be a project. Choose a folder of your own.",
        detail: `Hylla cannot write in ${dir}`,
        choose_project: true,
      } satisfies Refusal;
    }
    if (dir !== this.project && !dir.startsWith(`${this.project}/`)) {
      throw new Error(`the fake holds ${this.project}, not ${dir}`);
    }
    if (this.gone) {
      throw {
        error:
          "That folder is gone, or is not one Hylla can use. Choose a project.",
        detail: `${dir} is not a folder Hylla can save attachments for: No such file or directory (os error 2)`,
        choose_project: true,
      } satisfies Refusal;
    }
    return this.project;
  }

  /**
   * What `hylla_open_project` answers: the open project, which is no longer
   * open once its folder has gone.
   */
  openProject(): { project: string | null } {
    if (this.gone && this.opened === this.project) this.opened = null;
    return { project: this.opened };
  }

  /**
   * What `hylla_open_project_set` answers: a folder in the project opens it,
   * but outside a repository only when the person `chosen` it in the
   * project picker; a folder refused as no project, or gone, or outside a
   * repository and not chosen, leaves the open one as it was.
   */
  openProjectSet(dir: string, chosen = false): { project: string } {
    const project = this.projectOf(dir);
    if (!this.inRepo && !chosen) {
      throw {
        error:
          "That folder is not in a git repository. To use it as the project, choose it in the project picker.",
        detail: `${project} is not in a git repository; only a folder chosen in the project picker opens without one`,
        choose_project: true,
      } satisfies Refusal;
    }
    this.opens.push({ dir, chosen });
    this.opened = project;
    return { project };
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
    // the folder named is open in Hylla, where the file goes, then its size.
    if (
      this.open !== undefined &&
      !this.open.some((f) => part.dir === f || part.dir.startsWith(`${f}/`))
    ) {
      throw {
        error: "That folder is outside the folders open in Hylla.",
        detail: `Folder: ${part.dir}`,
        open_folder: part.dir,
      } satisfies Refusal;
    }
    const place = this.place();
    if (place.folder === null) {
      throw this.nowhere(place);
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
    if (part.send === undefined) {
      return { state: "saved", saved: this.keep(folder, part.name, bytes) };
    }
    // A file already saved for the same comment, in this folder under this
    // name or a numbered form of it, whose bytes begin these, is that file:
    // the same bytes are it again, and fewer are a save cut short, finished.
    const mine = this.forSend.get(part.send) ?? [];
    const at = mine.findIndex(
      (f) =>
        f.saved.path === `${folder}/${f.saved.file_name}` &&
        namedAs(f.saved.file_name, part.name) &&
        f.bytes.byteLength <= bytes.byteLength &&
        f.bytes.every((b, i) => bytes[i] === b),
    );
    if (at >= 0) {
      const before = mine[at].saved;
      if (mine[at].bytes.byteLength === bytes.byteLength) {
        return { state: "saved", saved: before };
      }
      const saved = this.described(folder, before.file_name, bytes);
      this.saved[this.saved.indexOf(before)] = saved;
      mine[at] = { saved, bytes };
      return { state: "saved", saved };
    }
    const saved = this.keep(folder, part.name, bytes);
    this.forSend.set(part.send, [...mine, { saved, bytes }]);
    return { state: "saved", saved };
  }

  /** Files on this computer a copy-in may read, by path. */
  private readonly sources = new Map<string, Uint8Array>();

  /** Puts a file at `path` on this computer, for a copy-in to read. */
  offer(path: string, bytes: Uint8Array): void {
    this.sources.set(path, bytes);
  }

  /**
   * What `hylla_attachment_copy_in` answers: the file at `source`, copied in
   * as a save of its bytes under its own name would be.
   */
  copyIn(source: string): SavedAttachment {
    const bytes = this.sources.get(source);
    if (bytes === undefined) {
      throw new Error(`the fake holds no file at ${source}`);
    }
    if (bytes.byteLength > this.maxBytes) {
      throw new Error("the fake does not answer a copy-in over the limit");
    }
    const name = source.slice(source.lastIndexOf("/") + 1);
    const place = this.place();
    if (place.folder === null) {
      throw this.nowhere(place);
    }
    return this.keep(place.folder, name, bytes);
  }

  /** The refusal for a file with no folder to go in. */
  private nowhere(place: AttachmentPlace): Refusal {
    return place.chosen || place.in_repo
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
        };
  }

  /** Keeps `bytes` as `name` in `folder`, numbered past any file there. */
  private keep(
    folder: string,
    name: string,
    bytes: Uint8Array,
  ): SavedAttachment {
    const taken = (file: string) =>
      this.saved.some((s) => s.path === `${folder}/${file}`);
    let n = 1;
    while (taken(numbered(name, n))) n += 1;
    const saved = this.described(folder, numbered(name, n), bytes);
    this.saved.push(saved);
    return saved;
  }

  /** `bytes` as the desktop describes them saved as `fileName` in `folder`. */
  private described(
    folder: string,
    fileName: string,
    bytes: Uint8Array,
  ): SavedAttachment {
    return {
      path: `${folder}/${fileName}`,
      file_name: fileName,
      size: bytes.byteLength,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      media_type: mediaType(fileName, bytes),
    };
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
        this.projectOf(String(a.dir));
        return this.place();
      case "hylla_attachment_place_choose":
        return this.choose(String(a.project), (a.folder as string) ?? null);
      case "hylla_attachment_copy_in":
        return this.copyIn(String(a.source));
      case "hylla_open_project":
        return this.openProject();
      case "hylla_open_project_set":
        return this.openProjectSet(String(a.dir), a.chosen === true);
      case "workspace_current_dir":
        return this.startedIn;
      // The home folder as `homeDir()` asks for it, then as the desktop
      // names it once opened.
      case "plugin:path|resolve_directory":
        return a.directory === HOME_DIRECTORY ? this.home : undefined;
      case "workspace_authorize":
        return this.home !== undefined && a.path === this.home
          ? this.home
          : undefined;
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
