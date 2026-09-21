import { FileExplorer, type FileExplorerHandle } from "@/modules/explorer";
import {
  SourceControlPanel,
  type useSourceControl,
} from "@/modules/source-control";
import type { FeatureKind } from "@/modules/tabs";
import {
  FolderGitTwoIcon,
  FolderTreeIcon,
  HierarchyCircle01Icon,
  KanbanIcon,
} from "@hugeicons/core-free-icons";
import type { ComponentProps, RefObject } from "react";
import { FeatureLaunchPanel } from "./FeatureLaunchPanel";
import type { SidebarPanel } from "./types";

/** What a panel needs from the shell. The shell never decides which panels exist. */
export type SidebarPanelContext = {
  explorerRef: RefObject<FileExplorerHandle | null>;
  explorerRoot: string | null;
  explorerGitDecorations: boolean;
  explorerActiveFilePath: string | null;
  sourceControl: ReturnType<typeof useSourceControl>;
  onOpenFile: (path: string, pin?: boolean) => void;
  onPathRenamed: (from: string, to: string) => void;
  onPathDeleted: (path: string) => void;
  onRevealInTerminal: (path: string) => void;
  onAttachFileToAgent: (path: string) => void;
  onOpenDiff: ComponentProps<typeof SourceControlPanel>["onOpenDiff"];
  onOpenGitGraph: () => void;
  onNavigateToPath: (path: string) => void;
  onOpenFeature: (kind: FeatureKind) => void;
};

export type HyllaSidebarPanel = SidebarPanel<SidebarPanelContext>;

/**
 * OUR SEED ROWS, not a policy. The declaration says which sidebar each lands
 * in and which side that sidebar sits on; a declared panel joins this list
 * later with no recompile (HYLLA.md §1).
 */
export const SIDEBAR_PANELS: readonly HyllaSidebarPanel[] = [
  {
    id: "explorer",
    label: "Files",
    icon: FolderTreeIcon,
    group: "primary",
    render: (ctx) => (
      <FileExplorer
        ref={ctx.explorerRef}
        rootPath={ctx.explorerRoot}
        gitStatus={ctx.explorerGitDecorations ? ctx.sourceControl.status : null}
        activeFilePath={ctx.explorerActiveFilePath}
        onOpenFile={ctx.onOpenFile}
        onPathRenamed={ctx.onPathRenamed}
        onPathDeleted={ctx.onPathDeleted}
        onRevealInTerminal={ctx.onRevealInTerminal}
        onAttachToAgent={ctx.onAttachFileToAgent}
      />
    ),
  },
  {
    id: "source-control",
    label: "Source Control",
    icon: FolderGitTwoIcon,
    group: "primary",
    badge: (ctx) => ctx.sourceControl.changedCount,
    render: (ctx) => (
      <SourceControlPanel
        open
        sourceControl={ctx.sourceControl}
        onOpenDiff={ctx.onOpenDiff}
        onOpenGitGraph={ctx.onOpenGitGraph}
        onOpenFile={ctx.onOpenFile}
        onNavigateToPath={ctx.onNavigateToPath}
      />
    ),
  },
  {
    id: "graph",
    label: "Graph",
    icon: HierarchyCircle01Icon,
    group: "secondary",
    render: (ctx) => (
      <FeatureLaunchPanel
        title="Knowledge graph"
        line="Your code as a graph you can walk."
        action="Open the graph"
        onOpen={() => ctx.onOpenFeature("graph")}
      />
    ),
  },
  {
    id: "board",
    label: "Board",
    icon: KanbanIcon,
    group: "secondary",
    render: (ctx) => (
      <FeatureLaunchPanel
        title="Board"
        line="Work in flight, by column."
        action="Open the board"
        onOpen={() => ctx.onOpenFeature("kanban")}
      />
    ),
  },
];
