/**
 * Adds NEW files: picked, pasted, dropped, or on the phone taken with the
 * camera or chosen from photos or files. The one "+" for adding a file, the
 * same on the desktop and the phone (DL-532): in the board's one composer (a
 * new card, a comment, an answer), and on the phone's bar above the keyboard
 * for the terminal.
 *
 * Each file is saved on the desktop, in the project's attachments folder,
 * and only then handed to `onSaved`, which decides what it is for: a card,
 * comment or answer carries it, the terminal or Compose is given its path.
 * The board never holds a file's bytes.
 *
 * Where a file goes is shown before it is added. A project outside any git
 * repository has no folder until the person chooses one, in Hylla's own file
 * browser; a file added before that waits for the choice, and nothing is
 * saved anywhere else. A refusal is said in words, never dropped.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { DropOverlay } from "@/components/ui/drop-overlay";
import { More } from "@/components/ui/fold-more";
import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
import { keptDrop } from "@/lib/fileDrop";
import {
  type AttachmentPlace,
  type HyllaClient,
  HyllaClientError,
  isTauriRuntime,
  type SavedAttachment,
} from "@/lib/hylla";
import { notAProject } from "@/lib/openProject";
import { useWorkingFolder } from "@/lib/workingFolder";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useTap } from "@/modules/terminal/lib/useTap";
import { Add01Icon, Cancel01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  lazy,
  type ReactElement,
  type ReactNode,
  type RefObject,
  Suspense,
  useCallback,
  useEffect,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";

const FolderPicker = lazy(() => import("./FolderPicker"));
const ProjectPicker = lazy(() =>
  import("./FolderPicker").then((m) => ({ default: m.ProjectPicker })),
);

/** Space between a bar and a refusal drawn above it. */
const BAR_GAP_PX = 4;

/** One file to add: its bytes from this device, or a path on the desktop. */
export type NewFile =
  | { kind: "bytes"; blob: Blob; name: string }
  | { kind: "path"; path: string };

function nameOf(file: NewFile): string {
  if (file.kind === "bytes") return file.name;
  const at = file.path.lastIndexOf("/");
  return at < 0 ? file.path : file.path.slice(at + 1);
}

/**
 * A name for a file that came with none or a generic one: a pasted picture
 * arrives as `image.png` every time, so the moment it was pasted tells two
 * apart.
 */
export function pastedName(file: File, now: Date = new Date()): string {
  const generic = file.name === "" || /^image\.\w+$/i.test(file.name);
  if (!generic) return file.name;
  const ext = file.name.includes(".")
    ? file.name.slice(file.name.lastIndexOf("."))
    : file.type.startsWith("image/")
      ? `.${file.type.slice("image/".length).replace("jpeg", "jpg")}`
      : "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `Pasted ${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())} ${pad(now.getHours())}.${pad(now.getMinutes())}.${pad(now.getSeconds())}${ext}`;
}

/**
 * Why the "+" asks for a project first: a new file is saved in the open
 * project, and with none open there is nowhere to save it. Said before
 * anything is picked, so nothing is picked only to be refused.
 */
export const NO_PROJECT = "No project is open. Choose one to add files.";

/**
 * Scrolls the box `line` scrolls in, and only that box, just far enough that
 * a `line` cut by the box's bottom edge reads whole. A line wholly below the
 * edge is left there: nothing of it shows cut, and moving the form further
 * would take what the person is filling in away from them.
 */
function uncut(line: HTMLElement): void {
  let area = line.parentElement;
  while (
    area !== null &&
    !/(auto|scroll)/.test(getComputedStyle(area).overflowY)
  ) {
    area = area.parentElement;
  }
  if (area === null) return;
  const r = line.getBoundingClientRect();
  const top = area.getBoundingClientRect().top + area.clientTop;
  const bottom = top + area.clientHeight;
  // Never so far that the line's own top goes above the box.
  if (
    r.top < bottom &&
    r.bottom > bottom &&
    r.top - (r.bottom - bottom) >= top
  ) {
    area.scrollTop += r.bottom - bottom;
  }
}

/**
 * Said of files dropped while what they are added to is being sent: added
 * then, they would be cleared with what was sent and never go anywhere.
 */
export const HELD_UNTIL_SENT = "Adding once sent:";

/** The folder Hylla keeps a project's own files in, under the project's root. */
const PROJECT_OWN = "/.hylla/";

/** `project`'s own folder, the only place its new files are saved under. */
export function ownFolderOf(project: string): string {
  return `${project}${PROJECT_OWN.slice(0, -1)}`;
}

/** Why a project outside any repository has no folder yet: Hylla asks once. */
export const NOT_IN_REPO =
  "Not in a git repository. You choose where files go.";

/**
 * Why a project whose folder is set outside its own `.hylla` folder has none:
 * the desktop's words for the same refusal, so the two never disagree.
 */
export const NOT_IN_OWN =
  "Files go in this project's .hylla folder. Choose a folder there.";

/**
 * A folder said short: from the project's name when it is inside `project`.
 * A folder under a project's own `.hylla` folder names that project itself,
 * so it is said from that project's name even where `project` is unknown or
 * another one; only a folder chosen outside any project is said in full.
 */
export function folderLabel(folder: string, project: string | null): string {
  if (project !== null) {
    const name = project.slice(project.lastIndexOf("/") + 1);
    if (folder === project) return name;
    if (folder.startsWith(`${project}/`))
      return `${name}/${folder.slice(project.length + 1)}`;
  }
  const own = folder.lastIndexOf(PROJECT_OWN);
  if (own > 0) {
    const root = folder.slice(0, own);
    return folderLabel(folder, root);
  }
  return folder;
}

/** Where a file goes, said short: inside the project, from the project's name. */
export function placeLabel(place: AttachmentPlace): string | null {
  return place.folder === null
    ? null
    : folderLabel(place.folder, place.project);
}

export type PlaceState =
  | { kind: "none" }
  | { kind: "loading" }
  | { kind: "ready"; place: AttachmentPlace }
  | { kind: "failed"; message: string; noProject?: boolean };

/**
 * Where a new file made while working in `dir` is saved, read from the
 * desktop whenever `dir` changes, and again whenever the window comes back
 * or focus comes into `around`: a project folder moved or deleted meanwhile
 * then asks for a project, never shows a place Hylla would refuse. The
 * setter takes a place the person has just chosen.
 */
export function useAttachmentPlace(
  client: HyllaClient,
  dir: string | null,
  around: HTMLElement | null = null,
): [PlaceState, (next: PlaceState) => void] {
  const [place, setPlace] = useState<PlaceState>({ kind: "none" });
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    const again = () => setAsked((n) => n + 1);
    const onShown = () => {
      if (document.visibilityState === "visible") again();
    };
    window.addEventListener("focus", again);
    document.addEventListener("visibilitychange", onShown);
    around?.addEventListener("focusin", again);
    return () => {
      window.removeEventListener("focus", again);
      document.removeEventListener("visibilitychange", onShown);
      around?.removeEventListener("focusin", again);
    };
  }, [around]);
  // A read again keeps what is said until it answers: "Finding where files
  // go…" on every return to the window would flicker.
  const readFor = useRef<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `asked` is the trigger.
  useEffect(() => {
    if (dir === null) {
      readFor.current = null;
      setPlace({ kind: "none" });
      return;
    }
    let live = true;
    if (readFor.current !== dir) setPlace({ kind: "loading" });
    readFor.current = dir;
    client.attachmentPlace(dir).then(
      (p) => live && setPlace({ kind: "ready", place: p }),
      (e: unknown) =>
        live &&
        setPlace({
          kind: "failed",
          message: refusalOf(e).message,
          // A folder that has gone, or is no project, asks for a project.
          noProject: notAProject(e),
        }),
    );
    return () => {
      live = false;
    };
  }, [client, dir, asked]);
  return [place, setPlace];
}

/**
 * Thrown by an `onSaved` that could not use a file the desktop did save, such
 * as a path with no shell to type it into: the person is told it was saved
 * and not put where they asked, never that it was not added.
 */
export class NotInserted extends Error {
  /** The full text behind "More", such as where the file was saved. */
  readonly detail: string | undefined;
  constructor(message: string, detail?: string) {
    super(message);
    this.name = "NotInserted";
    this.detail = detail;
  }
}

export interface Refusal {
  /** The alert's heading; "File not added" unless the file was saved. */
  title?: string;
  message: string;
  detail?: string;
}

export function refusalOf(e: unknown): Refusal {
  if (e instanceof NotInserted) {
    return {
      title: "Not inserted",
      message: e.message,
      ...(e.detail !== undefined ? { detail: e.detail } : {}),
    };
  }
  if (e instanceof HyllaClientError) {
    const detail = e.body?.detail;
    return {
      message: e.body?.error ?? e.message,
      ...(typeof detail === "string" ? { detail } : {}),
    };
  }
  return { message: e instanceof Error ? e.message : String(e) };
}

/** The project to choose a folder for, when `e` says one is needed first. */
function chooseFor(e: unknown): string | null {
  const project =
    e instanceof HyllaClientError ? e.body?.choose_folder_for : undefined;
  return typeof project === "string" ? project : null;
}

/** Why nothing is saved until the person chooses, when they chose not to. */
const NO_FOLDER_CHOSEN = "Hylla saves nothing until you choose a folder.";
const NO_PROJECT_CHOSEN = "Hylla saves nothing until you choose a project.";

/**
 * Saves one file for a caller that keeps its own hold on it, and so keeps its
 * own refusals: the same asking for a project or a folder as a file added at
 * the "+", with no refusal of the "+"'s own that a next file would clear.
 */
export interface FileSaver {
  /**
   * @throws what stopped it, a person's cancel at a chooser included.
   */
  save(file: Blob, name: string): Promise<SavedAttachment>;
}

export interface AddFilesProps {
  client: HyllaClient;
  /** The folder the person is working in; it decides the project. */
  dir: string | null;
  /**
   * Given each file once the desktop has saved it. What it is for is the
   * caller's: a refusal thrown here is shown like any other.
   */
  onSaved: (saved: SavedAttachment) => Promise<void> | void;
  /** A text box whose pasted files are added too, such as the one above. */
  pasteFrom?: RefObject<HTMLElement | null>;
  /** The button's words. */
  label?: string;
  disabled?: boolean;
  /**
   * The button alone, for a place with little room, such as beside Send in a
   * box pinned under a card's thread. Where the file goes is still read out
   * with the button, and said once a file is added.
   */
  compact?: boolean;
  /**
   * In a bar of buttons, such as the one above the phone's keyboard: a
   * refusal is drawn over what is above the bar rather than in the row, where
   * it would squeeze the buttons beside it.
   */
  inBar?: boolean;
  /**
   * Where a refusal is drawn, such as above the text box this "+" sits under:
   * drawn in the "+"'s own row it would push the "+" off its line, and below
   * a box pinned over the phone's keyboard it would be out of sight.
   */
  alertsIn?: HTMLElement | null;
  /**
   * Where a compact "+" says why it is held back, such as the line under the
   * row it sits in.
   */
  noteIn?: HTMLElement | null;
  /** Optional location help may share the caller's expandable details. */
  helpIn?: HTMLElement | null;
  /**
   * Where files dropped from Finder are taken: a drop anywhere on it is added
   * here, unless it lands on a drop region inside it, which takes its own.
   * Positioned, as the sign drawn over it while files are dragged over covers
   * it. The "+" and its words alone when not given; `null` while the caller's
   * element is not yet on the page.
   */
  dropRegion?: HTMLElement | null;
  /** What a drop here does, on the sign over the drop region. */
  dropSays?: string;
  /**
   * The key of the comment or card the files are added to, when they go
   * with one: a file taken out before it is sent is then removed from the
   * project once it lands.
   */
  send?: string;
  /**
   * The box this sits in already says, in its own words, why nothing can be
   * saved now: why the "+" cannot save is then heard with it, never shown as
   * a second reason beside the first.
   */
  whySaid?: boolean;
  /** Filled while this is mounted, for a caller saving a file of its own. */
  saver?: RefObject<FileSaver | null>;
}

/** Marks each element whose drops one "+" takes. */
const DROP_REGION = "data-file-drop-region";

/** The drop region an element is in: the innermost one around it. */
function regionOf(el: Element | null): Element | null {
  return el?.closest(`[${DROP_REGION}]`) ?? null;
}

export function AddFiles({
  client,
  dir,
  onSaved,
  pasteFrom,
  label = "Add file",
  disabled = false,
  compact = false,
  inBar = false,
  alertsIn = null,
  noteIn = null,
  helpIn = null,
  dropRegion,
  dropSays = "Drop files here to add them",
  send,
  whySaid = false,
  saver,
}: AddFilesProps): ReactElement {
  const off = disabled;
  const zone = useRef<HTMLFieldSetElement | null>(null);
  const [zoneEl, setZoneEl] = useState<HTMLFieldSetElement | null>(null);
  const attachZone = useCallback((el: HTMLFieldSetElement | null) => {
    zone.current = el;
    setZoneEl(el);
  }, []);
  const region: HTMLElement | null =
    dropRegion === undefined ? zoneEl : dropRegion;
  // Files are being dragged over the region: the sign shows.
  const [dragOver, setDragOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const statusId = useId();
  const placeId = useId();
  // Coming into the box being written is coming back to adding a file.
  const [place, setPlace] = useAttachmentPlace(client, dir, region ?? zoneEl);
  // No project to save into, or the one open has gone: the "+" asks for one
  // first, and why is said.
  const noProject =
    dir === null || (place.kind === "failed" && place.noProject === true);
  const [status, setStatus] = useState("");
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [busy, setBusy] = useState(false);
  // The project a folder is being chosen for, whether a project is being
  // chosen, and what waits on either choice.
  const [choosing, setChoosing] = useState<string | null>(null);
  const [choosingProject, setChoosingProject] = useState(false);
  const waiting = useRef<NewFile[]>([]);
  const phone = isPhoneBuild();
  // In a bar, a refusal spans the screen just above the bar, wherever along
  // it the "+" sits, so none of it runs off the edge.
  const [above, setAbove] = useState<number | null>(null);
  useLayoutEffect(() => {
    if (!inBar || refusal === null) return;
    const top = zone.current?.getBoundingClientRect().top;
    if (top !== undefined) setAbove(window.innerHeight - top + BAR_GAP_PX);
  }, [inBar, refusal]);
  // On a finger's lift: iOS WebKit can hold the click back.
  const dismissTap = useTap(() => setRefusal(null));
  const changeTap = useTap(() => {
    if (place.kind === "ready") setChoosing(place.place.project);
  });
  // With no project open, the "+" asks for one before anything is picked.
  const plusTap = useTap(() => {
    if (noProject) setChoosingProject(true);
    else input.current?.click();
  });
  // Drawn where the caller said, it is brought into view as it lands: in a
  // short box over the phone's keyboard that place can be scrolled away.
  const refusalBox = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    if (inBar || alertsIn === null || refusal === null) return;
    refusalBox.current?.scrollIntoView?.({ block: "nearest" });
  }, [inBar, alertsIn, refusal]);
  // Why the "+" asks for a project, never left cut in half by the fold of
  // the form it sits in: a part of it reads as the whole.
  const placeLine = useRef<HTMLSpanElement | null>(null);
  // Only heard, it has no fold to be cut by.
  const placeSeen = !whySaid;
  useLayoutEffect(() => {
    if (noProject && placeSeen && placeLine.current !== null) {
      uncut(placeLine.current);
    }
  }, [noProject, placeSeen]);

  // Read in the handlers below without making them change on every render.
  const latest = useRef({ client, dir, onSaved, off, send });
  latest.current = { client, dir, onSaved, off, send };
  // Files dropped while held back, as while a comment sends: added then, they
  // would be cleared with what was sent. Added once it is let go.
  const [held, setHeld] = useState<NewFile[]>([]);

  const add = useCallback(
    async (files: NewFile[], into?: string): Promise<void> => {
      const { client, onSaved, send } = latest.current;
      const dir = into ?? latest.current.dir;
      if (files.length === 0) return;
      setRefusal(null);
      if (dir === null) {
        // They wait for the project the person is asked for now.
        waiting.current = files;
        setChoosingProject(true);
        return;
      }
      setBusy(true);
      try {
        for (const [i, file] of files.entries()) {
          const name = nameOf(file);
          setStatus(`Saving ${name}…`);
          let saved: SavedAttachment;
          try {
            saved =
              file.kind === "bytes"
                ? await client.attachmentSave(dir, file.blob, file.name, send)
                : await client.attachmentCopyIn(dir, file.path, send);
          } catch (e) {
            const project = chooseFor(e);
            if (project !== null) {
              // This file and the ones after it wait for the folder.
              waiting.current = files.slice(i);
              setStatus("");
              setChoosing(project);
              return;
            }
            if (notAProject(e)) {
              // The open project has gone: they wait for the person to choose
              // another.
              waiting.current = files.slice(i);
              setStatus("");
              setChoosingProject(true);
              return;
            }
            setStatus("");
            setRefusal(refusalOf(e));
            return;
          }
          try {
            await onSaved(saved);
          } catch (e) {
            setStatus("");
            setRefusal(refusalOf(e));
            return;
          }
          setStatus(`Added ${saved.file_name}.`);
        }
      } finally {
        setBusy(false);
      }
    },
    [],
  );

  // A drop is never refused for arriving while the "+" is held back: it waits.
  const addDrop = useCallback(
    (files: NewFile[]): Promise<void> => {
      if (files.length === 0 || !latest.current.off) return add(files);
      setHeld((was) => [...was, ...files]);
      return Promise.resolve();
    },
    [add],
  );
  useEffect(() => {
    if (off || held.length === 0) return;
    setHeld([]);
    void add(held);
  }, [off, held, add]);

  // Pasted files: the text stays the box's, the files come here.
  useEffect(() => {
    const target = pasteFrom?.current;
    if (!target || off) return;
    const onPaste = (e: ClipboardEvent) => {
      const files = Array.from(e.clipboardData?.files ?? []);
      if (files.length === 0) return;
      e.preventDefault();
      void add(
        files.map((f) => ({ kind: "bytes", blob: f, name: pastedName(f) })),
      );
    };
    target.addEventListener("paste", onPaste);
    return () => target.removeEventListener("paste", onPaste);
  }, [pasteFrom, add, off]);

  // The region is marked, so a region inside it keeps its own drops. Held
  // back, it still takes them: a drop that went nowhere would say nothing.
  useEffect(() => {
    if (region === null) return;
    region.setAttribute(DROP_REGION, "");
    return () => {
      region.removeAttribute(DROP_REGION);
      setDragOver(false);
    };
  }, [region]);

  // What the desktop's drop catcher kept of a drop: a file macOS removes
  // once the drag ends is added from the copy made inside the drop.
  const addDropped = useCallback(
    async (tauriPaths: string[]): Promise<void> => {
      const { paths, problems } = await keptDrop(tauriPaths, null);
      if (paths.length === 0) {
        setRefusal({ message: problems.join(" ") || NO_PATH_DROP });
        return;
      }
      await addDrop(paths.map((path) => ({ kind: "path", path })));
      if (problems.length > 0) setRefusal({ message: problems.join(" ") });
    },
    [addDrop],
  );

  // The desktop window takes files dropped from Finder as paths: the web
  // view never sees their bytes. A drop counts when it lands in the region.
  useEffect(() => {
    if (phone || region === null || !isTauriRuntime()) return;
    const inRegion = (position: { x: number; y: number }): boolean => {
      const { x, y } = dropPointToCss(position);
      return regionOf(document.elementFromPoint(x, y)) === region;
    };
    let unlisten: (() => void) | null = null;
    let gone = false;
    let listening: Promise<() => void>;
    try {
      listening = getCurrentWebview().onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "leave") {
          setDragOver(false);
          return;
        }
        const mine = inRegion(p.position);
        if (p.type !== "drop") {
          setDragOver(mine);
          return;
        }
        setDragOver(false);
        if (mine) void addDropped(p.paths);
      });
    } catch (e) {
      listening = Promise.reject(e);
    }
    listening.then(
      (fn) => {
        if (gone) fn();
        else unlisten = fn;
      },
      // Dropping is one way in of three; picking and pasting still work.
      (e: unknown) => console.error("[hylla] new-file drop listen failed:", e),
    );
    return () => {
      gone = true;
      unlisten?.();
    };
  }, [phone, region, addDropped]);

  // A page with no desktop behind it is handed the dropped files' bytes.
  useEffect(() => {
    if (region === null) return;
    const mine = (e: DragEvent): boolean =>
      e.target instanceof Element &&
      regionOf(e.target) === region &&
      (e.dataTransfer?.types.includes("Files") ?? false);
    const onOver = (e: DragEvent) => {
      if (!mine(e)) {
        setDragOver(false);
        return;
      }
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
      setDragOver(true);
    };
    const onLeave = (e: DragEvent) => {
      const to = e.relatedTarget;
      if (!(to instanceof Node) || !region.contains(to)) setDragOver(false);
    };
    const onDrop = (e: DragEvent) => {
      if (!mine(e)) return;
      e.preventDefault();
      setDragOver(false);
      const files = Array.from(e.dataTransfer?.files ?? []);
      void addDrop(
        files.map((f) => ({ kind: "bytes", blob: f, name: f.name })),
      );
    };
    region.addEventListener("dragenter", onOver);
    region.addEventListener("dragover", onOver);
    region.addEventListener("dragleave", onLeave);
    region.addEventListener("drop", onDrop);
    return () => {
      region.removeEventListener("dragenter", onOver);
      region.removeEventListener("dragover", onOver);
      region.removeEventListener("dragleave", onLeave);
      region.removeEventListener("drop", onDrop);
    };
  }, [region, addDrop]);

  // A saver waiting on a chooser hears the project chosen, or null for a cancel.
  const asked = useRef<((project: string | null) => void) | null>(null);
  const answerAsked = useCallback((project: string | null): void => {
    const answer = asked.current;
    asked.current = null;
    answer?.(project);
  }, []);
  // A chooser gone with this "+" can never answer, and its caller must not wait.
  useEffect(() => () => answerAsked(null), [answerAsked]);
  const saveFile = useCallback(
    async (file: Blob, name: string): Promise<SavedAttachment> => {
      const ask = (open: () => void): Promise<string | null> => {
        answerAsked(null);
        return new Promise((resolve) => {
          asked.current = resolve;
          open();
        });
      };
      const askProject = async (): Promise<string> => {
        const project = await ask(() => setChoosingProject(true));
        if (project === null) throw new Error(NO_PROJECT_CHOSEN);
        return project;
      };
      let dir = latest.current.dir;
      // Each turn takes a person's choice, so it cannot run away.
      for (;;) {
        if (dir === null) dir = await askProject();
        const { client, send } = latest.current;
        try {
          return await client.attachmentSave(dir, file, name, send);
        } catch (e) {
          const project = chooseFor(e);
          if (project !== null) {
            const folderFor = await ask(() => setChoosing(project));
            if (folderFor === null) throw new Error(NO_FOLDER_CHOSEN);
          } else if (notAProject(e)) {
            dir = null;
          } else {
            throw e;
          }
        }
      }
    },
    [answerAsked],
  );
  useImperativeHandle(saver, () => ({ save: saveFile }), [saveFile]);

  const chosen = (next: AttachmentPlace): void => {
    setPlace({ kind: "ready", place: next });
    setChoosing(null);
    answerAsked(next.project);
    const files = waiting.current;
    waiting.current = [];
    void add(files);
  };
  const cancelChoosing = (): void => {
    const files = waiting.current;
    waiting.current = [];
    setChoosing(null);
    answerAsked(null);
    if (files.length > 0) {
      setRefusal({
        message: `Not added: ${files.map(nameOf).join(", ")}. ${NO_FOLDER_CHOSEN}`,
      });
    }
  };
  const projectChosen = (project: string): void => {
    setChoosingProject(false);
    // Every "+" saves into it from now on, here and on the paired device.
    useWorkingFolder.getState().set(project);
    answerAsked(project);
    const files = waiting.current;
    waiting.current = [];
    void add(files, project);
  };
  const cancelChoosingProject = (): void => {
    const files = waiting.current;
    waiting.current = [];
    setChoosingProject(false);
    answerAsked(null);
    if (files.length > 0) {
      setRefusal({
        message: `Not added: ${files.map(nameOf).join(", ")}. ${NO_PROJECT_CHOSEN}`,
      });
    }
  };

  const ready = place.kind === "ready" ? place.place : null;
  const where = ready === null ? null : placeLabel(ready);
  // A bar draws its refusal over the screen itself; anywhere else it goes
  // where the caller said, else under the "+".
  const placed = (alert: ReactElement): ReactNode =>
    !inBar && alertsIn !== null ? createPortal(alert, alertsIn) : alert;
  // Compact, why the "+" is held back is drawn on a line of its own where
  // the caller said: beside the button in a narrow box it wrapped to a word
  // a line.
  const beside = (note: ReactElement): ReactNode =>
    noteIn !== null ? createPortal(note, noteIn) : note;
  // Compact anywhere but a bar of keys, where a file goes is drawn too, with
  // the way to change it: the moment of adding is when a person picks.
  const placeShown =
    !(compact && inBar) && !(whySaid && (noProject || place.kind === "failed"));
  const noted = (note: ReactElement): ReactNode =>
    compact && placeShown
      ? helpIn !== null && !noProject && place.kind === "ready"
        ? createPortal(note, helpIn)
        : beside(note)
      : note;
  const change = ready !== null && !(compact && inBar) && (
    <Button
      type="button"
      variant="link"
      size={phone ? "touch" : "xs"}
      className="h-auto px-1"
      data-testid="add-files-change"
      // The line beside Send gives it a row of its own (`Composer`).
      data-add-files-change=""
      aria-label={
        ready.folder === null
          ? "Choose folder for files"
          : "Change where files go"
      }
      // Under a box typed in over the phone's keyboard, the press keeps
      // focus in the box and the lift acts: focus leaving drops the keyboard
      // and moves this from under the finger, so the press did nothing.
      onMouseDown={(e) => e.preventDefault()}
      {...changeTap}
    >
      {ready.folder === null ? "Choose folder" : "Change"}
    </Button>
  );
  const heldSays =
    held.length === 0
      ? null
      : `${HELD_UNTIL_SENT} ${held.map(nameOf).join(", ")}`;

  return (
    <fieldset
      ref={attachZone}
      aria-label={label}
      data-testid="add-files"
      // Positioned, so its out-of-sight parts (the file input, the words
      // heard with the "+") stay inside whatever scrolls it: placed against
      // the card instead, they reached past it and made the page scroll.
      className={`relative m-0 flex min-w-0 flex-col gap-1.5 border-0 p-0 ${
        inBar ? "shrink-0" : ""
      }`}
    >
      {dragOver &&
        region !== null &&
        createPortal(
          // Nearly opaque: over a card's own text, its words must read alone.
          <DropOverlay className="border-2 border-dashed border-primary bg-background/90">
            {dropSays}
          </DropOverlay>,
          region,
        )}
      {/* Compact, the "+" keeps its line beside Send and only its words wrap. */}
      <div
        className={`flex items-center gap-x-2 gap-y-1 ${compact ? "" : "flex-wrap"}`}
      >
        <Button
          type="button"
          // In a bar it is drawn as the keys beside it are.
          variant={compact && !inBar ? "ghost" : "outline"}
          size={
            compact
              ? // A bar's keys are all a finger's size.
                phone || inBar
                ? "icon-touch"
                : // Beside Send, and as easy to hit.
                  "icon-sm"
              : phone
                ? "touch"
                : "sm"
          }
          disabled={disabled || busy}
          aria-label={compact ? (busy ? "Adding…" : label) : undefined}
          title={compact ? label : undefined}
          aria-describedby={`${placeId} ${statusId}`}
          data-testid="add-files-button"
          // Under a box typed in over the phone's keyboard, the press keeps
          // focus in the box and the lift acts: focus leaving it dropped the
          // keyboard and moved the "+" from under the finger, so the first
          // tap did nothing.
          onMouseDown={(e) => e.preventDefault()}
          {...plusTap}
        >
          <HugeiconsIcon
            icon={Add01Icon}
            strokeWidth={2}
            data-icon={compact ? undefined : "inline-start"}
            aria-hidden="true"
          />
          {compact ? null : busy ? "Adding…" : label}
        </Button>
        <input
          ref={input}
          type="file"
          multiple
          // The phone's own sheet offers the camera, photos and files.
          className="sr-only"
          tabIndex={-1}
          aria-hidden="true"
          disabled={noProject}
          data-testid="add-files-input"
          onChange={(e) => {
            const files = Array.from(e.currentTarget.files ?? []);
            e.currentTarget.value = "";
            void add(
              files.map((f) => ({ kind: "bytes", blob: f, name: f.name })),
            );
          }}
        />
        {noted(
          <span
            ref={placeLine}
            id={placeId}
            data-testid="add-files-place"
            // Marks why the "+" is held back, which a line hidden while the
            // keyboard is up keeps (`phoneInputs.css`).
            data-add-files-why={noProject ? "" : undefined}
            data-add-files-error={place.kind === "failed" ? "" : undefined}
            // A bar of keys has no room for words: there it is heard with the
            // button, and the terminal it types into always has a folder.
            className={
              placeShown
                ? "min-w-0 text-small break-words text-muted-foreground"
                : "sr-only"
            }
          >
            {noProject
              ? NO_PROJECT
              : place.kind === "loading"
                ? "Finding where files go…"
                : place.kind === "failed"
                  ? place.message
                  : where !== null
                    ? `Saves to ${where}`
                    : ready === null
                      ? null
                      : ready.in_repo || ready.chosen
                        ? NOT_IN_OWN
                        : NOT_IN_REPO}
          </span>,
        )}
        {compact ? change !== false && noted(change) : change}
      </div>
      {!phone && !compact && (
        <p className="text-small text-muted-foreground">
          Or paste or drop files here.
        </p>
      )}
      {/* On the page before it has words: a live region added with its
          words already in it is not read out. */}
      {/* A polite live region with no role: the box or card this sits in
          has its own status line, which stays the one named status. */}
      <p
        id={statusId}
        aria-live="polite"
        data-testid="add-files-status"
        // Compact: what was added shows in the list of files beside it.
        className={compact ? "sr-only" : "text-body"}
      >
        {heldSays ?? status}
      </p>
      {compact &&
        heldSays !== null &&
        beside(
          // Compact, the status is only heard; files waiting are also seen,
          // or a drop would look lost until the send ends.
          <p
            data-testid="add-files-held"
            aria-hidden="true"
            className="min-w-0 text-small break-words text-muted-foreground"
          >
            {heldSays}
          </p>,
        )}
      {refusal !== null &&
        placed(
          <Alert
            ref={refusalBox}
            variant="destructive"
            data-tone="error"
            role="alert"
            className={
              inBar
                ? "fixed inset-x-4 z-50 w-auto shadow-md"
                : alertsIn !== null
                  ? "flex items-start gap-2"
                  : undefined
            }
            style={inBar ? { bottom: above ?? 0 } : undefined}
          >
            <div
              className={alertsIn !== null && !inBar ? "min-w-0 flex-1" : ""}
            >
              <AlertTitle>{refusal.title ?? "File not added"}</AlertTitle>
              <AlertDescription>
                <div>{refusal.message}</div>
                {refusal.detail !== undefined && (
                  <More title="More">{refusal.detail}</More>
                )}
                {inBar && (
                  // Drawn over the terminal, so it goes when the person is
                  // done reading it rather than staying on the output.
                  <Button
                    type="button"
                    variant="outline"
                    // A bar's keys are a finger's size; the alert's own red
                    // is for its words, not the button's.
                    size="touch"
                    className="mt-2 text-foreground"
                    onClick={() => setRefusal(null)}
                  >
                    Dismiss
                  </Button>
                )}
              </AlertDescription>
            </div>
            {!inBar && alertsIn !== null && (
              // Over the box being typed in, it goes when the person is done
              // reading it, as a refused send's does (`SendRefused`), on the
              // one line it shares with the words, so it takes no row.
              <Button
                type="button"
                variant="ghost"
                size="icon-touch"
                aria-label="Dismiss this error"
                // The press keeps focus in the box being typed in, as the
                // fold arrow's does: focus leaving it gives the thread its
                // room back (`phoneInputs.css`), which moved this button from
                // under the pointer before the click, and the keyboard went.
                onMouseDown={(e) => e.preventDefault()}
                {...dismissTap}
              >
                <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
              </Button>
            )}
          </Alert>,
        )}
      {choosingProject && (
        <Suspense fallback={null}>
          <ProjectPicker
            client={client}
            onChosen={projectChosen}
            onCancel={cancelChoosingProject}
          />
        </Suspense>
      )}
      {choosing !== null && (
        <Suspense fallback={null}>
          <FolderPicker
            client={client}
            project={choosing}
            current={ready?.project === choosing ? ready : null}
            onChosen={chosen}
            onCancel={cancelChoosing}
          />
        </Suspense>
      )}
    </fieldset>
  );
}
