/**
 * A picture, a PDF, a video or a sound, shown in the editor's place.
 *
 * One viewer on both devices (DL-456). A file a board card links is read by
 * its attachment id (`linkedFiles.ts`): the desktop reads it itself, the phone
 * over the link, and a PDF is drawn by Hylla's own PDF view from those bytes
 * either way. Any other file is read from this device's disk, which only the
 * desktop has; the phone says it cannot show one rather than drawing nothing.
 *
 * ERROR SURFACE (HYLLA.md §9): a file that cannot be read renders
 * `[role="alert"][data-tone="error"]` with the reason.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { PdfView } from "@/features/kanban/pdf/PdfView";
import type { PdfEngine } from "@/features/kanban/pdf/pdfEngine";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { convertFileSrc } from "@tauri-apps/api/core";
import { type ReactElement, useEffect, useRef, useState } from "react";
import { ImageView } from "./ImageView";
import { useCardFileFull } from "./lib/cardFileView";
import { type LinkedFile, useLinkedFile } from "./lib/linkedFiles";

export type MediaKind = "image" | "video" | "audio" | "pdf";

const BY_EXTENSION: Record<string, MediaKind> = {
  png: "image",
  jpg: "image",
  jpeg: "image",
  gif: "image",
  webp: "image",
  svg: "image",
  ico: "image",
  // The phone's camera writes these; WebKit, the only engine on iOS and the
  // desktop's on macOS, draws them.
  heic: "image",
  heif: "image",
  mp4: "video",
  webm: "video",
  ogg: "video",
  mov: "video",
  mp3: "audio",
  wav: "audio",
  flac: "audio",
  aac: "audio",
  m4a: "audio",
  pdf: "pdf",
};

/** What the file at `path` shows as, by its extension; `null` for none. */
export function mediaKind(path: string): MediaKind | null {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  return BY_EXTENSION[ext] ?? null;
}

const BY_MEDIA_TYPE: Record<string, MediaKind> = {
  "image/png": "image",
  "image/jpeg": "image",
  "image/gif": "image",
  "image/webp": "image",
  "image/svg+xml": "image",
  "image/heic": "image",
  "image/heif": "image",
  "application/pdf": "pdf",
};

/**
 * What a file shows as. A card's file carries the type read off its bytes,
 * which outranks its name: a name may have no extension, or the wrong one.
 */
export function mediaKindOf(
  path: string,
  linked: LinkedFile | undefined,
): MediaKind | null {
  const sniffed = linked?.mediaType.toLowerCase();
  if (sniffed !== undefined && sniffed in BY_MEDIA_TYPE)
    return BY_MEDIA_TYPE[sniffed] ?? null;
  return mediaKind(path);
}

/** Said on the phone for a file it has no way to read. */
export const PHONE_CANNOT_SHOW =
  "This device can't show this file. Open it from its card, or on the computer.";

type Source =
  | { kind: "loading" }
  | { kind: "url"; url: string }
  | { kind: "pdf"; data: ArrayBuffer }
  | { kind: "failed"; message: string };

/**
 * Where the file's bytes come from: its card's link when it has one, else
 * this device's disk. A URL minted here is released when it is no longer
 * shown.
 */
function useSource(
  path: string,
  kind: MediaKind,
  linked: LinkedFile | undefined,
): Source {
  const [source, setSource] = useState<Source>({ kind: "loading" });
  useEffect(() => {
    let live = true;
    let minted: string | null = null;
    const fail = (e: unknown) =>
      live &&
      setSource({
        kind: "failed",
        message: e instanceof Error ? e.message : String(e),
      });
    setSource({ kind: "loading" });
    if (linked !== undefined) {
      linked.read().then((bytes) => {
        if (!live) return;
        if (kind === "pdf") {
          setSource({ kind: "pdf", data: bytes });
          return;
        }
        minted = URL.createObjectURL(
          new Blob([bytes], { type: linked.mediaType }),
        );
        setSource({ kind: "url", url: minted });
      }, fail);
    } else if (isPhoneBuild()) {
      setSource({ kind: "failed", message: PHONE_CANNOT_SHOW });
    } else if (kind === "pdf") {
      fetch(convertFileSrc(path))
        .then((r) => {
          if (!r.ok) throw new Error(`${r.status} ${r.statusText}`.trim());
          return r.arrayBuffer();
        })
        .then((data) => live && setSource({ kind: "pdf", data }), fail);
    } else {
      setSource({ kind: "url", url: convertFileSrc(path) });
    }
    return () => {
      live = false;
      if (minted !== null) URL.revokeObjectURL(minted);
    };
  }, [path, kind, linked]);
  return source;
}

/** A PDF, with its page count and zoom held above the pages that scroll. */
function PdfPane({
  data,
  name,
  engine,
}: {
  data: ArrayBuffer;
  name: string;
  engine?: PdfEngine;
}): ReactElement {
  const scroller = useRef<HTMLElement>(null);
  // State, not a ref: the PDF view renders again once this exists.
  const [own, setControls] = useState<HTMLElement | null>(null);
  // A card's file on the phone puts the page count in the controls a tap
  // shows, so the pages keep the whole screen (DL-677 item 1).
  const full = useCardFileFull();
  const controls = full === null ? own : full.slot;
  return (
    <div className="flex h-full min-h-0 w-full flex-col">
      {full === null && <div ref={setControls} className="shrink-0" />}
      <section
        ref={scroller}
        data-testid="editor-pdf"
        aria-label={`${name} contents`}
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
        tabIndex={0}
        // Both ways: a zoomed page is wider than the view.
        className="min-h-0 flex-1 overflow-auto focus-visible:outline-2 focus-visible:outline-ring"
      >
        <PdfView
          data={data}
          scroller={scroller}
          controls={controls}
          engine={engine}
          bare={full !== null}
        />
      </section>
    </div>
  );
}

/**
 * @param engine the PDF engine; a test passes its own
 */
export function MediaView({
  path,
  kind,
  engine,
}: {
  path: string;
  kind: MediaKind;
  engine?: PdfEngine;
}): ReactElement {
  const linked = useLinkedFile(path);
  const source = useSource(path, kind, linked);
  const name = path.split("/").pop() ?? path;
  if (source.kind === "loading") {
    return (
      <p
        role="status"
        className="flex h-full items-center justify-center text-body text-muted-foreground"
      >
        Loading…
      </p>
    );
  }
  if (source.kind === "failed") {
    return (
      <div className="flex h-full items-center justify-center p-4">
        <Alert variant="destructive" data-tone="error" className="max-w-md">
          <AlertTitle>Can't show this file</AlertTitle>
          <AlertDescription>{source.message}</AlertDescription>
        </Alert>
      </div>
    );
  }
  if (source.kind === "pdf") {
    return <PdfPane data={source.data} name={name} engine={engine} />;
  }
  const url = source.url;
  if (kind === "image") return <ImageView url={url} name={name} />;
  return (
    <div className="flex h-full min-h-0 flex-col items-center justify-center overflow-auto bg-background p-4">
      {kind === "video" && (
        // biome-ignore lint/a11y/useMediaCaption: local media preview opens arbitrary files with no caption track
        <video
          controls
          preload="metadata"
          className="max-h-full max-w-full"
          src={url}
        />
      )}
      {kind === "audio" && (
        // biome-ignore lint/a11y/useMediaCaption: local media preview opens arbitrary files with no caption track
        <audio
          controls
          preload="metadata"
          className="w-full max-w-md"
          src={url}
        />
      )}
    </div>
  );
}
