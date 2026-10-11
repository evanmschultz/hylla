import { DropOverlay as DropSign } from "@/components/ui/drop-overlay";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import type { SearchAddon } from "@xterm/addon-search";
import { Fragment } from "react";
import { useTerminalDropStore } from "./lib/dropStore";
import { leafIds, type PaneNode } from "./lib/panes";
import type { RemoteTarget } from "./lib/remote-bridge";
import { TerminalPane, type TerminalPaneHandle } from "./TerminalPane";

type LeafBundle = {
  setRef: (h: TerminalPaneHandle | null) => void;
  onSearchReady: (leafId: number, addon: SearchAddon) => void;
  onCwd: (leafId: number, cwd: string) => void;
  onExit: (leafId: number, code: number) => void;
};

type Props = {
  node: PaneNode;
  tabVisible: boolean;
  activeLeafId: number;
  blocks: boolean;
  remote?: RemoteTarget;
  onFocusLeaf: (leafId: number) => void;
  /** The person dragged split `splitId` to `sizes`, percent per pane. */
  onSplitSized: (splitId: number, sizes: number[]) => void;
  getBundle: (leafId: number) => LeafBundle;
};

export function PaneTreeView(props: Props) {
  const { node } = props;
  if (node.kind === "leaf") {
    const { tabVisible, activeLeafId, blocks, remote, onFocusLeaf, getBundle } =
      props;
    const focused = node.id === activeLeafId;
    const b = getBundle(node.id);
    return (
      // This boundary is not itself an interactive control. It observes
      // descendant pointer/focus capture solely to synchronize pane ownership;
      // assigning an ARIA role would misrepresent the terminal subtree.
      <div
        onPointerDownCapture={() => {
          if (!focused) onFocusLeaf(node.id);
        }}
        // Catches focus from Tab, programmatic focus, or any path that
        // skips pointerdown — keeps activeLeafId in sync with DOM focus.
        onFocusCapture={() => {
          if (!focused) onFocusLeaf(node.id);
        }}
        data-pane-leaf={node.id}
        // Read by the file drop: a shell on another computer cannot open a
        // file dropped on this device.
        data-pane-remote={remote ? "" : undefined}
        className="relative h-full w-full"
      >
        <TerminalPane
          leafId={node.id}
          visible={tabVisible}
          focused={focused}
          initialCwd={node.cwd}
          blocks={blocks}
          remote={remote}
          ref={b.setRef}
          onSearchReady={b.onSearchReady}
          onCwd={b.onCwd}
          onExit={b.onExit}
        />
        <DropOverlay leafId={node.id} />
      </div>
    );
  }

  const paneId = (child: PaneNode) => `pane-${child.id}`;
  // Opened at the sizes the person last dragged it to (DL-606); only their
  // own drag or key changes them.
  const kept =
    node.sizes?.length === node.children.length
      ? Object.fromEntries(
          node.children.map((c, i) => [paneId(c), node.sizes?.[i] ?? 0]),
        )
      : undefined;
  return (
    <ResizablePanelGroup
      orientation={node.dir === "row" ? "horizontal" : "vertical"}
      defaultLayout={kept}
      onLayoutChanged={(layout, meta) => {
        if (!meta.isUserInteraction) return;
        const sizes = node.children.map((c) => layout[paneId(c)]);
        if (sizes.every((s) => typeof s === "number"))
          props.onSplitSized(node.id, sizes);
      }}
    >
      {node.children.map((child, i) => (
        // Keyed by the subtree's first leaf, not the node id: when a leaf is
        // split in place, the replacing split node gets a fresh id and would
        // otherwise remount the surviving pane.
        <Fragment key={leafIds(child)[0]}>
          {i > 0 && <ResizableHandle />}
          <ResizablePanel id={paneId(child)} minSize="10%">
            <PaneTreeView {...props} node={child} />
          </ResizablePanel>
        </Fragment>
      ))}
    </ResizablePanelGroup>
  );
}

function DropOverlay({ leafId }: { leafId: number }) {
  const active = useTerminalDropStore((s) => s.targetLeafId === leafId);
  if (!active) return null;
  return <DropSign className="text-body">Drop file path here</DropSign>;
}
