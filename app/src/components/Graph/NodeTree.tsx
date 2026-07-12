import type { JSX } from "solid-js";
import { For, Show, createMemo } from "solid-js";
import type { GraphNode, GraphView } from "../../api/types";
import { CONTAINS_EDGE_FAMILY } from "../../lib/layout";
import "./NodeTree.css";

export interface NodeTreeProps {
  view: GraphView;
  folded: ReadonlySet<string>;
  onToggleFold: (id: string) => void;
  selectedId: string | null;
  onSelect: (id: string) => void;
}

interface TreeShape {
  byId: Map<string, GraphNode>;
  childrenOf: Map<string, string[]>;
  roots: string[];
}

/** Derives the `contains`-edge hierarchy once per `view` — the DOM-native
 * fold/unfold affordance the graph view's block-folding acceptance line
 * needs (canvas alone has no accessible click target). */
function buildTree(view: GraphView): TreeShape {
  const byId = new Map(view.nodes.map((n) => [n.core.id, n]));
  const childrenOf = new Map<string, string[]>();
  const hasParent = new Set<string>();
  for (const edge of view.edges) {
    if (edge.edge_family !== CONTAINS_EDGE_FAMILY) continue;
    const kids = childrenOf.get(edge.from) ?? [];
    kids.push(edge.to);
    childrenOf.set(edge.from, kids);
    hasParent.add(edge.to);
  }
  const roots = view.nodes
    .map((n) => n.core.id)
    .filter((id) => !hasParent.has(id));
  return { byId, childrenOf, roots };
}

function TreeNode(props: {
  id: string;
  tree: TreeShape;
  folded: ReadonlySet<string>;
  onToggleFold: (id: string) => void;
  selectedId: string | null;
  onSelect: (id: string) => void;
}): JSX.Element {
  const node = () => props.tree.byId.get(props.id);
  const children = () => props.tree.childrenOf.get(props.id) ?? [];
  const isFolded = () => props.folded.has(props.id);

  return (
    <li class="hy-node-tree__item">
      <div
        class="hy-node-tree__row"
        data-selected={props.selectedId === props.id}
      >
        <Show
          when={children().length > 0}
          fallback={<span class="hy-node-tree__spacer" />}
        >
          <button
            type="button"
            class="hy-node-tree__toggle"
            data-testid={`fold-toggle-${props.id}`}
            aria-label={isFolded() ? `Expand ${node()?.core.name}` : `Collapse ${node()?.core.name}`}
            aria-expanded={!isFolded()}
            onClick={() => props.onToggleFold(props.id)}
          >
            {isFolded() ? "+" : "−"}
          </button>
        </Show>
        <button
          type="button"
          class="hy-node-tree__label"
          onClick={() => props.onSelect(props.id)}
        >
          {node()?.core.name}
        </button>
      </div>
      <Show when={children().length > 0 && !isFolded()}>
        <ul class="hy-node-tree__children">
          <For each={children()}>
            {(childId) => (
              <TreeNode
                id={childId}
                tree={props.tree}
                folded={props.folded}
                onToggleFold={props.onToggleFold}
                selectedId={props.selectedId}
                onSelect={props.onSelect}
              />
            )}
          </For>
        </ul>
      </Show>
    </li>
  );
}

/** Accessible outline of `view`'s containment hierarchy: the fold/unfold
 * control surface for the graph view (SPEC "block folding"), and a
 * name-first alternative to the canvas for locating a specific node. */
export function NodeTree(props: NodeTreeProps): JSX.Element {
  const tree = createMemo(() => buildTree(props.view));

  return (
    <nav class="hy-node-tree" aria-label="Graph outline" data-testid="node-tree">
      <ul class="hy-node-tree__list">
        <For each={tree().roots}>
          {(rootId) => (
            <TreeNode
              id={rootId}
              tree={tree()}
              folded={props.folded}
              onToggleFold={props.onToggleFold}
              selectedId={props.selectedId}
              onSelect={props.onSelect}
            />
          )}
        </For>
      </ul>
    </nav>
  );
}
