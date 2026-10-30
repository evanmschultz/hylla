import { VIEW_NAME } from "@/lib/viewNames";
import { FileExplorer, type FileExplorerHandle } from "@/modules/explorer";
import {
  SourceControlPanel,
  type useSourceControl,
} from "@/modules/source-control";
import type { FeatureKind } from "@/modules/tabs";
import ComputerTerminal02Icon from "@hugeicons/core-free-icons/ComputerTerminal02Icon";
import FolderGitTwoIcon from "@hugeicons/core-free-icons/FolderGitTwoIcon";
import FolderTreeIcon from "@hugeicons/core-free-icons/FolderTreeIcon";
import HierarchyCircle01Icon from "@hugeicons/core-free-icons/HierarchyCircle01Icon";
import KanbanIcon from "@hugeicons/core-free-icons/KanbanIcon";
import type { ComponentProps, ReactNode, RefObject } from "react";
import { TerminalsPanel, type TerminalsPanelProps } from "./TerminalsPanel";
import { type SidebarPanel, TERMINALS_VIEW } from "./types";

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
  /** The running terminals and the ways to reach or start one. */
  terminals: TerminalsPanelProps;
  /** The live view, or on the phone a way to open it. The shell owns both. */
  featurePanel: (kind: FeatureKind, label: string) => ReactNode;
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
    id: TERMINALS_VIEW,
    label: "Terminals",
    icon: ComputerTerminal02Icon,
    group: "primary",
    render: (ctx) => <TerminalsPanel {...ctx.terminals} />,
  },
  {
    id: "graph",
    label: VIEW_NAME.graph,
    icon: HierarchyCircle01Icon,
    group: "secondary",
    render: (ctx) => ctx.featurePanel("graph", VIEW_NAME.graph),
  },
  {
    id: "board",
    label: VIEW_NAME.kanban,
    icon: KanbanIcon,
    group: "secondary",
    render: (ctx) => ctx.featurePanel("kanban", VIEW_NAME.kanban),
  },
];

/** The view id a feature goes by, in a sidebar and in the main area alike. */
export const FEATURE_VIEW: Record<FeatureKind, string> = {
  graph: "graph",
  kanban: "board",
};

export const KIND_OF_VIEW: ReadonlyMap<string, FeatureKind> = new Map(
  (Object.keys(FEATURE_VIEW) as FeatureKind[]).map((k) => [FEATURE_VIEW[k], k]),
);

/** The phone's drawer cannot hold a live view, so it offers to open one. */
export const FEATURE_LAUNCH: Record<
  FeatureKind,
  { title: string; line: string; action: string }
> = {
  graph: {
    title: "Knowledge graph",
    line: "Your code as a graph you can walk.",
    action: `Open the ${VIEW_NAME.graph.toLowerCase()}`,
  },
  kanban: {
    title: VIEW_NAME.kanban,
    line: "Work in flight, by column.",
    action: `Open the ${VIEW_NAME.kanban.toLowerCase()}`,
  },
};
