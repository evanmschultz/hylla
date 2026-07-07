import type { JSX } from "solid-js";
import { For, Show, createMemo } from "solid-js";
import type { GraphView } from "../../api/types";
import { Panel } from "../../ui/Panel";
import { Tag } from "../../ui/Tag";
import "./GraphSidePanel.css";

export interface GraphSidePanelProps {
  view: GraphView;
  selectedId: string | null;
}

/**
 * Selected-node detail (the "full path on hover/panel" half of the labels
 * acceptance line — the canvas/tree only ever show the short display name)
 * plus the concept-community legend (the DOM-visible half of "concept
 * groups rendered as visually-distinct communities", alongside
 * `GraphCanvas`'s cluster halos).
 */
export function GraphSidePanel(props: GraphSidePanelProps): JSX.Element {
  const selected = createMemo(() =>
    props.view.nodes.find((n) => n.core.id === props.selectedId),
  );

  return (
    <div class="hy-graph-side-panel">
      <Panel class="hy-graph-side-panel__section" aria-label="Selected node">
        <h2 class="hy-graph-side-panel__heading">Node</h2>
        <Show
          when={selected()}
          fallback={<p class="hy-graph-side-panel__empty">No node selected.</p>}
        >
          {(node) => (
            <dl class="hy-graph-side-panel__detail" data-testid="node-detail">
              <dt>Name</dt>
              <dd>{node().core.name}</dd>
              <dt>Kind</dt>
              <dd>
                <Tag>{node().core.kind}</Tag>
              </dd>
              <dt>Full path</dt>
              <dd class="hy-graph-side-panel__path">{node().core.id}</dd>
              <Show when={node().core.locator}>
                {(locator) => (
                  <>
                    <dt>File</dt>
                    <dd class="hy-graph-side-panel__path">
                      {locator().file_path}:{locator().start_line}
                    </dd>
                  </>
                )}
              </Show>
            </dl>
          )}
        </Show>
      </Panel>

      <Panel class="hy-graph-side-panel__section" aria-label="Concept communities">
        <h2 class="hy-graph-side-panel__heading">Communities</h2>
        <Show
          when={props.view.communities.length > 0}
          fallback={<p class="hy-graph-side-panel__empty">No concept groups yet.</p>}
        >
          <ul class="hy-graph-side-panel__communities" data-testid="community-list">
            <For each={props.view.communities}>
              {(community) => (
                <li
                  class="hy-graph-side-panel__community"
                  data-testid={`community-${community.slug}`}
                  data-member-count={community.members.length}
                >
                  <span>{community.slug}</span>
                  <Tag tone="accent">{community.members.length}</Tag>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </Panel>
    </div>
  );
}
