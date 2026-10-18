import { cn, isMarkdownPath } from "@/lib/utils";
import { MarkdownViewToggle } from "@/modules/markdown";
import type { EditorTab, Tab } from "@/modules/tabs";
import { type ReactNode, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { CardFilePager } from "./CardFilePager";
import { EditorPane, type EditorPaneHandle } from "./EditorPane";
import { useCardFileFull } from "./lib/cardFileView";

/**
 * The box an editor sits in. A card's file on the phone has none: it fills
 * the screen, and its Raw and Rendered switch goes into the controls a tap
 * shows (DL-677 item 1). Anywhere else, a framed pane with the switch over
 * its corner.
 */
function EditorFrame({
  toggle,
  children,
}: {
  toggle?: (touch: boolean) => ReactNode;
  children: ReactNode;
}) {
  const full = useCardFileFull();
  if (full === null) {
    return (
      <div className="relative h-full overflow-hidden rounded-md border border-border/60 bg-background">
        {toggle?.(false)}
        {children}
      </div>
    );
  }
  return (
    <div className="relative h-full overflow-hidden bg-background">
      {toggle !== undefined &&
        full.slot !== null &&
        createPortal(toggle(true), full.slot)}
      {children}
    </div>
  );
}

type Props = {
  tabs: Tab[];
  activeId: number;
  onDirtyChange: (id: number, dirty: boolean) => void;
  registerHandle: (id: number, handle: EditorPaneHandle | null) => void;
  onCloseTab: (id: number) => void;
  onSetMarkdownView: (id: number, mode: "rendered" | "raw") => void;
};

export function EditorStack({
  tabs,
  activeId,
  onDirtyChange,
  registerHandle,
  onCloseTab,
  onSetMarkdownView,
}: Props) {
  const editors = tabs.filter(
    (t): t is EditorTab => t.kind === "editor" && !t.cold,
  );

  // Stable per-tab callbacks. Inline arrows in `ref` and `onDirtyChange`
  // change identity every render, which makes React detach+reattach the ref
  // callback and re-invoke `onDirtyChange`, triggering setState loops in
  // the parent. Memoizing per id keeps each callback's identity stable.
  const registerRef = useRef(registerHandle);
  const dirtyRef = useRef(onDirtyChange);
  const closeRef = useRef(onCloseTab);

  useEffect(() => {
    registerRef.current = registerHandle;
  }, [registerHandle]);
  useEffect(() => {
    dirtyRef.current = onDirtyChange;
  }, [onDirtyChange]);
  useEffect(() => {
    closeRef.current = onCloseTab;
  }, [onCloseTab]);

  const refCallbacks = useRef(
    new Map<number, (h: EditorPaneHandle | null) => void>(),
  );
  const dirtyCallbacks = useRef(new Map<number, (dirty: boolean) => void>());
  const closeCallbacks = useRef(new Map<number, () => void>());

  const getRefCallback = (id: number) => {
    let cb = refCallbacks.current.get(id);
    if (!cb) {
      cb = (h: EditorPaneHandle | null) => registerRef.current(id, h);
      refCallbacks.current.set(id, cb);
    }
    return cb;
  };
  const getDirtyCallback = (id: number) => {
    let cb = dirtyCallbacks.current.get(id);
    if (!cb) {
      cb = (dirty: boolean) => dirtyRef.current(id, dirty);
      dirtyCallbacks.current.set(id, cb);
    }
    return cb;
  };
  const getCloseCallback = (id: number) => {
    let cb = closeCallbacks.current.get(id);
    if (!cb) {
      cb = () => closeRef.current(id);
      closeCallbacks.current.set(id, cb);
    }
    return cb;
  };

  // Drop callback entries for closed tabs to avoid unbounded growth.
  useEffect(() => {
    const live = new Set(editors.map((t) => t.id));
    for (const id of refCallbacks.current.keys()) {
      if (!live.has(id)) refCallbacks.current.delete(id);
    }
    for (const id of dirtyCallbacks.current.keys()) {
      if (!live.has(id)) dirtyCallbacks.current.delete(id);
    }
    for (const id of closeCallbacks.current.keys()) {
      if (!live.has(id)) closeCallbacks.current.delete(id);
    }
  }, [editors]);

  if (editors.length === 0) return null;
  return (
    <div className="relative h-full w-full">
      {editors.map((t) => {
        const visible = t.id === activeId;
        return (
          <div
            key={t.id}
            className={cn(
              "absolute inset-0",
              !visible && "invisible pointer-events-none",
            )}
            aria-hidden={!visible}
            // Hidden tabs stay laid out, so only the path tells one file's
            // editor from another's that holds the same text.
            data-editor-path={t.path}
          >
            <CardFilePager path={t.path} active={visible}>
              <EditorFrame
                toggle={
                  isMarkdownPath(t.path)
                    ? (touch) => (
                        <MarkdownViewToggle
                          mode="raw"
                          onChange={(mode) => onSetMarkdownView(t.id, mode)}
                          renderedDisabled={t.dirty}
                          renderedHint="Save to preview"
                          placement={touch ? "inline" : "overlay"}
                          touch={touch}
                        />
                      )
                    : undefined
                }
              >
                <EditorPane
                  ref={getRefCallback(t.id)}
                  path={t.path}
                  active={visible}
                  overrideLanguage={t.overrideLanguage}
                  onDirtyChange={getDirtyCallback(t.id)}
                  onClose={getCloseCallback(t.id)}
                />
              </EditorFrame>
            </CardFilePager>
          </div>
        );
      })}
    </div>
  );
}
