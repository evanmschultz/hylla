import type { Tab } from "@/modules/tabs";
import type { SearchAddon } from "@xterm/addon-search";
import { useEffect, useMemo, useRef } from "react";
import { ClipboardAlert } from "./components/ClipboardAlert";
import { TerminalFontAlert } from "./components/TerminalFontAlert";
import { ActiveTerminalKeyBar } from "./components/TerminalKeyBar";
import { selectLiveTerminals } from "./lib/liveTerminals";
import { leafIds } from "./lib/panes";
import { PaneTreeView } from "./PaneTreeView";
import type { TerminalPaneHandle } from "./TerminalPane";

type Props = {
  tabs: Tab[];
  activeId: number;
  /** Register/unregister handle by leaf id (not tab id). */
  registerHandle: (leafId: number, handle: TerminalPaneHandle | null) => void;
  onSearchReady: (leafId: number, addon: SearchAddon) => void;
  onCwd: (leafId: number, cwd: string) => void;
  onExit: (leafId: number, code: number) => void;
  onFocusLeaf: (tabId: number, leafId: number) => void;
  /** The person dragged a split to `sizes`, percent per pane (DL-606). */
  onSplitSized: (tabId: number, splitId: number, sizes: number[]) => void;
  /** Phone-width layout: adds the key bar and touch gestures. */
  compact?: boolean;
};

type Bundle = {
  setRef: (h: TerminalPaneHandle | null) => void;
  onSearchReady: (leafId: number, addon: SearchAddon) => void;
  onCwd: (leafId: number, cwd: string) => void;
  onExit: (leafId: number, code: number) => void;
};

export function TerminalStack({
  tabs,
  activeId,
  registerHandle,
  onSearchReady,
  onCwd,
  onExit,
  onFocusLeaf,
  onSplitSized,
  compact = false,
}: Props) {
  const terminals = useMemo(() => selectLiveTerminals(tabs), [tabs]);

  const registerRef = useRef(registerHandle);
  const searchReadyRef = useRef(onSearchReady);
  const cwdRef = useRef(onCwd);
  const exitRef = useRef(onExit);
  useEffect(() => {
    registerRef.current = registerHandle;
  }, [registerHandle]);
  useEffect(() => {
    searchReadyRef.current = onSearchReady;
  }, [onSearchReady]);
  useEffect(() => {
    cwdRef.current = onCwd;
  }, [onCwd]);
  useEffect(() => {
    exitRef.current = onExit;
  }, [onExit]);

  const bundles = useRef(new Map<number, Bundle>());
  const getBundle = (leafId: number): Bundle => {
    let b = bundles.current.get(leafId);
    if (!b) {
      b = {
        setRef: (h) => registerRef.current(leafId, h),
        onSearchReady: (id, addon) => searchReadyRef.current(id, addon),
        onCwd: (id, cwd) => cwdRef.current(id, cwd),
        onExit: (id, code) => exitRef.current(id, code),
      };
      bundles.current.set(leafId, b);
    }
    return b;
  };

  useEffect(() => {
    const live = new Set<number>();
    for (const t of terminals)
      for (const id of leafIds(t.paneTree)) live.add(id);
    for (const id of bundles.current.keys()) {
      if (!live.has(id)) bundles.current.delete(id);
    }
  }, [terminals]);

  const surface = useRef<HTMLDivElement>(null);

  return (
    <div className="flex h-full w-full flex-col">
      <div ref={surface} className="relative min-h-0 w-full flex-1">
        {terminals.map((t) => {
          const tabVisible = t.id === activeId;
          return (
            <div
              key={t.id}
              className="absolute inset-0"
              style={{
                visibility: tabVisible ? "visible" : "hidden",
                pointerEvents: tabVisible ? "auto" : "none",
              }}
              aria-hidden={!tabVisible}
            >
              <PaneTreeView
                node={t.paneTree}
                tabVisible={tabVisible}
                activeLeafId={t.activeLeafId}
                blocks={t.blocks ?? false}
                remote={t.remote}
                onFocusLeaf={(leafId) => onFocusLeaf(t.id, leafId)}
                onSplitSized={(splitId, sizes) =>
                  onSplitSized(t.id, splitId, sizes)
                }
                getBundle={getBundle}
              />
            </div>
          );
        })}
        <div className="absolute inset-x-2 bottom-2 z-20 flex flex-col gap-2">
          <TerminalFontAlert />
          <ClipboardAlert />
        </div>
      </div>
      <ActiveTerminalKeyBar
        tabs={terminals}
        activeId={activeId}
        compact={compact}
        surface={surface}
      />
    </div>
  );
}
