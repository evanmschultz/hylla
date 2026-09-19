import type { FeatureKind } from "@/modules/tabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { HierarchyCircle01Icon, KanbanIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { DesktopSessions } from "./DesktopSessions";

type Props = {
  onOpenFeature: (kind: FeatureKind) => void;
  /** Null where no desktop is paired: there are no desktop sessions to list. */
  desktop: { device: string; onAttach: (target: RemoteTarget) => void } | null;
};

const FEATURES = [
  { kind: "graph", label: "Graph", icon: HierarchyCircle01Icon },
  { kind: "kanban", label: "Kanban", icon: KanbanIcon },
] as const;

/** The drawer's reach beyond files: the graph, the board, the desktop's terminals. */
export function PhoneDrawerSection({ onOpenFeature, desktop }: Props) {
  return (
    <div className="flex shrink-0 flex-col gap-2 border-t border-border/60 p-2">
      <div className="flex gap-1">
        {FEATURES.map((f) => (
          <button
            key={f.kind}
            type="button"
            onClick={() => onOpenFeature(f.kind)}
            className="flex flex-1 items-center justify-center gap-1.5 rounded-md py-2 text-xs font-medium text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground"
          >
            <HugeiconsIcon icon={f.icon} size={14} />
            {f.label}
          </button>
        ))}
      </div>
      {desktop ? (
        <DesktopSessions device={desktop.device} onAttach={desktop.onAttach} />
      ) : null}
    </div>
  );
}
