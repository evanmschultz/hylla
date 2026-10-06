/**
 * Adds NEW files: picked, pasted, dropped, or on the phone taken with the
 * camera or chosen from photos or files. The one "+" for adding a file, the
 * same on the desktop and the phone (DL-532): on a card, on an answer, and on
 * the phone's bar above the keyboard for the terminal.
 *
 * Each file is saved on the desktop, in the project's attachments folder,
 * and only then handed to `onSaved`, which decides what it is for: a card
 * links to it, an answer carries it, the terminal or Compose is given its
 * path. The board never holds a file's bytes.
 *
 * Where a file goes is shown before it is added. A project outside any git
 * repository has no folder until the person chooses one, in Hylla's own file
 * browser; a file added before that waits for the choice, and nothing is
 * saved anywhere else. A refusal is said in words, never dropped.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { dropPointToCss } from "@/lib/dropPoint";
import {
  type AttachmentPlace,
  type HyllaClient,
  HyllaClientError,
  isTauriRuntime,
  type SavedAttachment,
} from "@/lib/hylla";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { Add01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  lazy,
  type ReactElement,
  type RefObject,
  Suspense,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

const FolderPicker = lazy(() => import("./FolderPicker"));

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
 * A folder said short: from the project's name when it is inside `project`,
 * in full otherwise.
 */
export function folderLabel(folder: string, project: string | null): string {
  if (project === null) return folder;
  const name = project.slice(project.lastIndexOf("/") + 1);
  if (folder === project) return name;
  return folder.startsWith(`${project}/`)
    ? `${name}/${folder.slice(project.length + 1)}`
    : folder;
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
  | { kind: "failed"; message: string };

/**
 * Where a new file made while working in `dir` is saved, read from the
 * desktop whenever `dir` changes; nothing is read while `paused`. The setter
 * takes a place the person has just chosen.
 */
export function useAttachmentPlace(
  client: HyllaClient,
  dir: string | null,
  paused = false,
): [PlaceState, (next: PlaceState) => void] {
  const [place, setPlace] = useState<PlaceState>({ kind: "none" });
  useEffect(() => {
    if (dir === null || paused) {
      setPlace({ kind: "none" });
      return;
    }
    let live = true;
    setPlace({ kind: "loading" });
    client.attachmentPlace(dir).then(
      (p) => live && setPlace({ kind: "ready", place: p }),
      (e: unknown) =>
        live && setPlace({ kind: "failed", message: refusalOf(e).message }),
    );
    return () => {
      live = false;
    };
  }, [client, dir, paused]);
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

interface Refusal {
  /** The alert's heading; "File not added" unless the file was saved. */
  title?: string;
  message: string;
  detail?: string;
}

function refusalOf(e: unknown): Refusal {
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
   * The button alone, for a place with little room where the same place is
   * already shown, such as an answer under a card's own Add file. Where the
   * file goes is still read out with the button, and said once it is added.
   */
  compact?: boolean;
  /**
   * In a bar of buttons, such as the one above the phone's keyboard: a
   * refusal is drawn over what is above the bar rather than in the row, where
   * it would squeeze the buttons beside it.
   */
  inBar?: boolean;
  /**
   * Why adding waits, said in one line in place of where files go. Nothing
   * is looked up, picked, pasted, dropped or saved while it is set.
   */
  waitsOn?: string;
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
  waitsOn,
}: AddFilesProps): ReactElement {
  const paused = waitsOn !== undefined;
  // Paused takes every way in, as `disabled` does, but keeps the button
  // reachable so its line is heard.
  const off = disabled || paused;
  const zone = useRef<HTMLFieldSetElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const statusId = useId();
  const placeId = useId();
  const [place, setPlace] = useAttachmentPlace(client, dir, paused);
  const [status, setStatus] = useState("");
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [busy, setBusy] = useState(false);
  // The project a folder is being chosen for, and what waits on the choice.
  const [choosing, setChoosing] = useState<string | null>(null);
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

  // Read in the handlers below without making them change on every render.
  const latest = useRef({ client, dir, onSaved });
  latest.current = { client, dir, onSaved };

  const add = useCallback(async (files: NewFile[]): Promise<void> => {
    const { client, dir, onSaved } = latest.current;
    if (files.length === 0) return;
    setRefusal(null);
    if (dir === null) {
      setRefusal({ message: "Open a folder first." });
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
              ? await client.attachmentSave(dir, file.blob, file.name)
              : await client.attachmentCopyIn(dir, file.path);
        } catch (e) {
          const project = chooseFor(e);
          if (project !== null) {
            // This file and the ones after it wait for the folder.
            waiting.current = files.slice(i);
            setStatus("");
            setChoosing(project);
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
  }, []);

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

  // The desktop window takes files dropped from Finder as paths: the web
  // view never sees their bytes. A drop counts when it lands on this zone.
  useEffect(() => {
    if (phone || off || !isTauriRuntime()) return;
    let unlisten: (() => void) | null = null;
    let gone = false;
    let listening: Promise<() => void>;
    try {
      listening = getCurrentWebview().onDragDropEvent((e) => {
        if (e.payload.type !== "drop") return;
        const { x, y } = dropPointToCss(e.payload.position);
        const at = document.elementFromPoint(x, y);
        if (!at || !zone.current?.contains(at)) return;
        void add(e.payload.paths.map((path) => ({ kind: "path", path })));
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
  }, [phone, off, add]);

  const chosen = (next: AttachmentPlace): void => {
    setPlace({ kind: "ready", place: next });
    setChoosing(null);
    const files = waiting.current;
    waiting.current = [];
    void add(files);
  };
  const cancelChoosing = (): void => {
    const files = waiting.current;
    waiting.current = [];
    setChoosing(null);
    if (files.length > 0) {
      setRefusal({
        message: `Not added: ${files.map(nameOf).join(", ")}. Hylla saves nothing until you choose a folder.`,
      });
    }
  };

  const ready = place.kind === "ready" ? place.place : null;
  const where = ready === null ? null : placeLabel(ready);

  return (
    <fieldset
      ref={zone}
      aria-label={label}
      data-testid="add-files"
      // Compact sits beside a label; a refusal, or the line saying why
      // adding waits, takes the whole width.
      className={`m-0 flex min-w-0 flex-col gap-1.5 border-0 p-0 ${
        inBar
          ? "shrink-0"
          : compact && (refusal !== null || paused)
            ? "basis-full"
            : ""
      }`}
      onDragOver={(e) => {
        if (off || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
      }}
      onDrop={(e) => {
        const files = Array.from(e.dataTransfer.files);
        if (off || files.length === 0) return;
        e.preventDefault();
        void add(files.map((f) => ({ kind: "bytes", blob: f, name: f.name })));
      }}
    >
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <Button
          type="button"
          // In a bar it is drawn as the keys beside it are.
          variant={compact && !inBar ? "ghost" : "outline"}
          size={
            compact
              ? // A bar's keys are all a finger's size.
                phone || inBar
                ? "icon-touch"
                : "icon-xs"
              : phone
                ? "touch"
                : "sm"
          }
          disabled={(disabled || busy) && !paused}
          aria-disabled={paused ? "true" : undefined}
          className={paused ? "cursor-not-allowed opacity-50" : undefined}
          aria-label={compact ? (busy ? "Adding…" : label) : undefined}
          title={compact ? label : undefined}
          aria-describedby={`${placeId} ${statusId}`}
          data-testid="add-files-button"
          onClick={() => {
            if (!paused) input.current?.click();
          }}
        >
          <HugeiconsIcon
            icon={Add01Icon}
            strokeWidth={2}
            data-icon={compact ? undefined : "inline-start"}
            aria-hidden="true"
          />
          {compact ? null : busy ? "Adding…" : label}
        </Button>
        {!paused && (
          <input
            ref={input}
            type="file"
            multiple
            // The phone's own sheet offers the camera, photos and files.
            className="sr-only"
            tabIndex={-1}
            aria-hidden="true"
            data-testid="add-files-input"
            onChange={(e) => {
              const files = Array.from(e.currentTarget.files ?? []);
              e.currentTarget.value = "";
              void add(
                files.map((f) => ({ kind: "bytes", blob: f, name: f.name })),
              );
            }}
          />
        )}
        {paused ? (
          // Shown in full even when compact: the button alone, dimmed, could
          // read as broken.
          <p
            id={placeId}
            data-testid="add-files-waits"
            className="min-w-0 text-xs font-medium break-words text-foreground"
          >
            {waitsOn}
          </p>
        ) : (
          <span
            id={placeId}
            data-testid="add-files-place"
            // Compact: heard with the button, not drawn; the same place is
            // shown in full by the card's own Add file above.
            className={
              compact
                ? "sr-only"
                : "min-w-0 text-xs break-words text-muted-foreground"
            }
          >
            {place.kind === "none"
              ? "No folder is open."
              : place.kind === "loading"
                ? "Finding where files go…"
                : place.kind === "failed"
                  ? place.message
                  : where !== null
                    ? `Saves to ${where}`
                    : ready !== null
                      ? "Not in a git repository. You choose where files go."
                      : null}
          </span>
        )}
        {ready !== null && !compact && !paused && (
          <Button
            type="button"
            variant="link"
            size={phone ? "touch" : "xs"}
            className="px-1"
            onClick={() => setChoosing(ready.project)}
          >
            {ready.folder === null ? "Choose folder" : "Change"}
          </Button>
        )}
      </div>
      {!phone && !compact && !paused && (
        <p className="text-xs text-muted-foreground">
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
        className={compact ? "sr-only" : "text-sm"}
      >
        {status}
      </p>
      {refusal !== null && (
        <Alert
          variant="destructive"
          data-tone="error"
          role="alert"
          className={
            inBar ? "fixed inset-x-4 z-50 w-auto shadow-md" : undefined
          }
          style={inBar ? { bottom: above ?? 0 } : undefined}
        >
          <AlertTitle>{refusal.title ?? "File not added"}</AlertTitle>
          <AlertDescription>
            <div>{refusal.message}</div>
            {refusal.detail !== undefined && (
              <details className="mt-1">
                <summary className="cursor-pointer underline-offset-2 hover:underline">
                  More
                </summary>
                <div className="mt-1 break-all whitespace-pre-line">
                  {refusal.detail}
                </div>
              </details>
            )}
            {inBar && (
              // Drawn over the terminal, so it goes when the person is done
              // reading it rather than staying on the output.
              <Button
                type="button"
                variant="outline"
                // A bar's keys are a finger's size; the alert's own red is
                // for its words, not the button's.
                size="touch"
                className="mt-2 text-foreground"
                onClick={() => setRefusal(null)}
              >
                Dismiss
              </Button>
            )}
          </AlertDescription>
        </Alert>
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
