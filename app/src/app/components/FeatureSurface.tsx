import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import { VIEW_NAME } from "@/lib/viewNames";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import type { FeatureKind } from "@/modules/tabs";
import * as React from "react";
import { holdFocus } from "./holdFocus";
import { ViewFrame } from "./ViewFrame";

const PAGES = {
  graph: React.lazy(() =>
    import.meta.env.VITE_GRAPH_INSPECTION_COMPARISON === "true"
      ? import("@/features/graph/NodeInspectionComparison")
      : import("@/features/graph/GraphPage"),
  ),
  kanban: React.lazy(() => import("@/features/kanban/KanbanPage")),
};

export const FEATURE_TITLE: Record<FeatureKind, string> = VIEW_NAME;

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
          <AlertTitle>
            {FEATURE_TITLE[this.props.kind]} failed to load
          </AlertTitle>
          <AlertDescription>{error.message}</AlertDescription>
        </Alert>
      </div>
    );
  }
}

/** A folded sidebar shows its view a render or two after it is asked to unfold. */
const SHOW_WAIT_FRAMES = 30;

/**
 * Focuses `el` once it is on screen. A view asked into a folded sidebar is
 * adopted only after the sidebar has unfolded, and focus on a detached node
 * goes nowhere. Focus the view itself has put somewhere inside it by then
 * stays there: a question opened from a notice has its answer box focused,
 * and taking focus to the view's edge would lose it.
 */
export function focusWhenShown(el: HTMLElement | null): () => void {
  let frame = 0;
  let left = SHOW_WAIT_FRAMES;
  const tryFocus = () => {
    if (el?.isConnected && el.getClientRects().length > 0) {
      if (el.contains(document.activeElement) && document.activeElement !== el)
        return;
      holdFocus(el);
      return;
    }
    if (left-- > 0) frame = requestAnimationFrame(tryFocus);
    else console.warn("view focus: the view was not shown in time");
  };
  tryFocus();
  return () => cancelAnimationFrame(frame);
}

type Props = {
  kind: FeatureKind;
  /**
   * What the app offers for this view where it is now. The board shows them
   * beside its own heading; the graph, which has none, gets a thin named bar.
   */
  actions?: React.ReactNode;
  /**
   * Focus moves here each time this changes to a number, so a screen reader
   * says where the user landed. Null by default: a view that is simply present
   * must not take focus from the terminal at startup.
   */
  focusKey?: number | null;
  /** Opens a file where every file opens; a board card's files go there. */
  onOpenFile?: (path: string, linked: LinkedFile) => void;
  /** Whether the view is on screen now, rather than kept behind a tab. */
  shown?: boolean;
  onCardOpenChange?: (open: boolean) => void;
};

/**
 * A page that can also run standalone, mounted inside the app. The transform
 * makes this box the containing block for the page's `fixed` overlays, and
 * the height overrides keep its viewport-tall roots inside the box instead of
 * under the header and status bar.
 */
export function FeatureSurface({
  kind,
  actions,
  focusKey = null,
  onOpenFile,
  onCardOpenChange,
  shown = true,
}: Props) {
  const title = FEATURE_TITLE[kind];
  const ref = React.useRef<HTMLElement>(null);
  React.useEffect(() => {
    if (focusKey === null) return;
    return focusWhenShown(ref.current);
  }, [focusKey]);

  const loading = (
    <div
      className="flex h-full items-center justify-center"
      role="status"
      aria-label={`Loading ${title.toLowerCase()}`}
    >
      <Spinner className="size-6" />
    </div>
  );
  const page =
    kind === "kanban" ? (
      <PAGES.kanban
        actions={actions}
        onOpenFile={onOpenFile}
        shown={shown}
        onCardOpenChange={onCardOpenChange}
      />
    ) : (
      <PAGES.graph />
    );
  const body = (
    <FeatureCrash kind={kind}>
      <React.Suspense fallback={loading}>{page}</React.Suspense>
    </FeatureCrash>
  );
  const framed = kind === "graph" && actions !== undefined;

  return (
    <section
      ref={ref}
      tabIndex={-1}
      aria-label={title}
      data-feature-surface={kind}
      // The view's own text size, when the person gave it one.
      data-font-surface={kind === "kanban" ? "board" : "graph"}
      className="@container absolute inset-0 overflow-auto bg-background outline-none [transform:translateZ(0)] [&_.h-dvh]:h-full [&_.min-h-dvh]:min-h-full"
    >
      {framed ? (
        <ViewFrame label={title} actions={actions}>
          {body}
        </ViewFrame>
      ) : (
        body
      )}
    </section>
  );
}
