import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import type { FeatureKind } from "@/modules/tabs";
import * as React from "react";

const PAGES: Record<
  FeatureKind,
  React.LazyExoticComponent<React.ComponentType>
> = {
  graph: React.lazy(() => import("@/features/graph/GraphPage")),
  kanban: React.lazy(() => import("@/features/kanban/KanbanPage")),
};

const TITLE: Record<FeatureKind, string> = { graph: "Graph", kanban: "Kanban" };

class FeatureCrash extends React.Component<
  { kind: FeatureKind; children: React.ReactNode },
  { error: Error | null }
> {
  override state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error): { error: Error } {
    return { error };
  }

  override render(): React.ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div className="flex h-full items-center justify-center p-6">
        <Alert variant="destructive" data-tone="error" className="max-w-md">
          <AlertTitle>{TITLE[this.props.kind]} failed to load</AlertTitle>
          <AlertDescription>{error.message}</AlertDescription>
        </Alert>
      </div>
    );
  }
}

/**
 * A page built as its own window, mounted as a tab. The transform makes this
 * box the containing block for the page's `fixed` overlays, and the height
 * overrides keep its viewport-tall roots inside the tab instead of under the
 * header and status bar.
 */
export function FeatureSurface({ kind }: { kind: FeatureKind }) {
  const Page = PAGES[kind];
  return (
    <div
      data-feature-surface={kind}
      className="absolute inset-0 overflow-auto [transform:translateZ(0)] [&_.h-dvh]:h-full [&_.min-h-dvh]:min-h-full"
    >
      <FeatureCrash kind={kind}>
        <React.Suspense
          fallback={
            <div
              className="flex h-full items-center justify-center"
              role="status"
              aria-label={`Loading ${TITLE[kind].toLowerCase()}`}
            >
              <Spinner className="size-6" />
            </div>
          }
        >
          <Page />
        </React.Suspense>
      </FeatureCrash>
    </div>
  );
}
