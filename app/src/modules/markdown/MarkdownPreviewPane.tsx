import { useViewZoom } from "@/lib/useViewZoom";
import { cn } from "@/lib/utils";
import {
  clampTextZoom,
  domFinder,
  FIND_ROOM_VAR,
  scaleTextRoles,
  useCardFileFull,
  useOfferFinder,
} from "@/modules/editor/lib/cardFileView";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { MarkdownText } from "./MarkdownText";
import { MarkdownViewToggle } from "./MarkdownViewToggle";

type ReadResult =
  | { kind: "text"; content: string; size: number }
  | { kind: "binary"; size: number }
  | { kind: "toolarge"; size: number; limit: number };

type Status =
  | { kind: "loading" }
  | { kind: "ready"; content: string }
  | { kind: "binary" }
  | { kind: "toolarge"; size: number; limit: number }
  | { kind: "error"; message: string };

type Props = {
  path: string;
  visible: boolean;
  onSetView: (mode: "rendered" | "raw") => void;
};

export function MarkdownPreviewPane({ path, visible, onSetView }: Props) {
  const [status, setStatus] = useState<Status>({ kind: "loading" });
  // A card's file on the phone fills the screen with no frame, its Raw and
  // Rendered switch in the controls a tap shows, and its words zoom by pinch
  // and can be searched (DL-677 items 1, 2 and 5).
  const full = useCardFileFull();
  const [scroller, setScroller] = useState<HTMLElement | null>(null);
  const words = useRef<HTMLDivElement>(null);
  const { level, gestures } = useViewZoom(
    full === null ? null : scroller,
    clampTextZoom,
  );
  const finder = useMemo(() => domFinder(() => words.current), []);
  useOfferFinder(full === null ? null : finder);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the words are measured again when they are first drawn
  useLayoutEffect(() => {
    if (words.current !== null) scaleTextRoles(words.current, level);
  }, [level, status.kind]);

  useEffect(() => {
    let cancelled = false;
    setStatus({ kind: "loading" });
    invoke<ReadResult>("fs_read_file", {
      path,
      workspace: currentWorkspaceEnv(),
    })
      .then((res) => {
        if (cancelled) return;
        if (res.kind === "text") {
          setStatus({ kind: "ready", content: res.content });
        } else if (res.kind === "binary") {
          setStatus({ kind: "binary" });
        } else {
          setStatus({ kind: "toolarge", size: res.size, limit: res.limit });
        }
      })
      .catch((e) => {
        if (!cancelled) setStatus({ kind: "error", message: String(e) });
      });
    return () => {
      cancelled = true;
    };
  }, [path]);

  const toggle =
    full === null ? (
      // On its own line, so it never covers the text's first line in a
      // narrow pane; it sits where the Raw view's switch does.
      <MarkdownViewToggle
        mode="rendered"
        onChange={onSetView}
        placement="inline"
        className="mt-3 mr-3 self-end"
      />
    ) : (
      full.slot !== null &&
      createPortal(
        <MarkdownViewToggle
          mode="rendered"
          onChange={onSetView}
          placement="inline"
          touch
        />,
        full.slot,
      )
    );

  return (
    <div
      className={cn(
        "relative flex h-full w-full flex-col overflow-hidden bg-background",
        full === null && "rounded-md border border-border/60",
        !visible && "pointer-events-none",
      )}
    >
      {toggle}
      <div
        ref={setScroller}
        data-testid="markdown-scroller"
        className="flex-1 overflow-auto overscroll-contain"
      >
        <div
          ref={words}
          data-testid="markdown-words"
          data-zoom={Math.round(level * 100)}
          // One finger scrolls; two pinch the words, never the whole app.
          // Its own text role, so the words below draw at the pinched size;
          // inherited from the page, the size is fixed before it gets here.
          className={full === null ? "px-8 py-6" : "px-4 text-body"}
          style={
            full === null
              ? undefined
              : {
                  touchAction: "pan-x pan-y",
                  paddingTop: "calc(var(--safe-top, 0px) + 1rem)",
                  // Room under the last line for Find's bar while it is
                  // open, so a hit there scrolls above it.
                  paddingBottom: `calc(var(--safe-bottom, 0px) + 1rem + var(${FIND_ROOM_VAR}, 0px))`,
                }
          }
          {...(full === null ? {} : gestures)}
        >
          {status.kind === "loading" && (
            <p className="text-body text-muted-foreground">Loading…</p>
          )}
          {status.kind === "error" && (
            <p className="text-body text-destructive">
              Failed to read file: {status.message}
            </p>
          )}
          {status.kind === "binary" && (
            <p className="text-body text-muted-foreground">
              Binary file — cannot render as markdown.
            </p>
          )}
          {status.kind === "toolarge" && (
            <p className="text-body text-muted-foreground">
              File is {status.size} bytes; limit {status.limit}.
            </p>
          )}
          {status.kind === "ready" && (
            <MarkdownText className="select-text" text={status.content} />
          )}
        </div>
      </div>
    </div>
  );
}
