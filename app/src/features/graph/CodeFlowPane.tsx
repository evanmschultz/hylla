/**
 * The graph pane's flow: what calls one node and what it calls, one hop each
 * way, read by `flowView` and drawn by {@link FlowPane}.
 *
 * The focus and the selection are two things. The focus is the node the flow
 * is centred on; the selection is the store's, which the info box shows. On
 * mount the selection is the focus. A click on a box selects it and keeps the
 * focus; going in (Enter, or a double click) centres the flow on the box,
 * with one new read, while the last drawing stays on screen. A node picked
 * outside the pane (a search hit, a row of the info box) is a new focus, and
 * a new scope drops the focus: its nodes are others.
 * The pane keeps its own pin. A box selected here is a new selection, so the
 * map's pin goes with the old one, as after any pick off the map.
 *
 * The flow reads again when the graph's head moves. With no scope yet, or
 * no node picked, one line says so and nothing is read.
 */

import { FlowPane, type FlowPaneWords } from "@/features/flow/FlowPane";
import {
  CODE_NOUNS,
  codeFlowLeftOut,
  fromCodeFlow,
} from "@/features/flow/fromCodeFlow";
import {
  type FlowMapping,
  type FlowReadWords,
  useFlowRead,
} from "@/features/flow/useBoardFlow";
import type { AppStore } from "@/lib/appStore";
import {
  type CodeFlow,
  createHyllaClient,
  type HyllaClient,
  type Scope,
} from "@/lib/hylla";
import {
  type ReactElement,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useGraphStore } from "./store";
import { useGraphFlowDirection } from "./useGraphPaneLayout";

export const PICK_A_NODE =
  "Pick a node to trace its calls: search for it, or pick it in the Graph layout.";
export const NO_SCOPE =
  "The graph's scope is not known yet, so there is no flow to read.";
export const MISSING_NODE = "The picked node is not in the graph at this time.";
export const NO_NODES = "There are no nodes here to show.";

export const CODE_FLOW_READ_WORDS: FlowReadWords = {
  none: PICK_A_NODE,
  loading: "Reading the node's calls…",
  failed: "Could not read the node's calls",
};

export const CODE_FLOW_WORDS: FlowPaneWords = {
  ...CODE_NOUNS,
  layingOut: "Laying out the nodes…",
  layoutFailed: "Could not lay out the nodes",
};

/** No choice of the caller's changes the mapping, so its key never moves. */
export const CODE_FLOW_MAPPING: FlowMapping<CodeFlow> = {
  key: () => "code",
  state: (flow) => {
    if (flow === null || flow.missing_focus)
      return { state: "missing", words: MISSING_NODE };
    if (flow.nodes.length === 0) return { state: "empty", words: NO_NODES };
    return {
      state: "ready",
      input: fromCodeFlow(flow),
      leftOut: codeFlowLeftOut(flow),
      error: null,
    };
  },
};

/** How far the flow walks each way. */
const HOPS = 1;

export function CodeFlowPane({
  client,
  store,
}: {
  /** Injected client (tests); defaults to auto-detect. */
  readonly client?: HyllaClient;
  /** Where the direction is kept, as for {@link useGraphFlowDirection}. */
  readonly store?: AppStore | null;
}): ReactElement {
  const scope = useGraphStore((s) => s.scope);
  const selection = useGraphStore((s) => s.selection);
  const select = useGraphStore((s) => s.select);
  const head = useGraphStore((s) => s.head);
  const [direction, setDirection] = useGraphFlowDirection(store);
  const [focus, setFocus] = useState<string | null>(selection);
  const scopeKey = scope === null ? null : JSON.stringify(scope);
  // Dropped in the render that sees the new scope, so no read asks the new
  // scope for the old node.
  const [focusScope, setFocusScope] = useState(scopeKey);
  if (focusScope !== scopeKey) {
    setFocusScope(scopeKey);
    if (focusScope !== null) setFocus(null);
  }
  /** The selection the pane itself made last: it moves no focus. It counts
   * once, so the same node picked again from outside later moves the focus. */
  const own = useRef<string | null>(null);
  useEffect(() => {
    const mine = own.current;
    own.current = null;
    if (selection !== null && selection !== mine) setFocus(selection);
  }, [selection]);

  const api = useMemo(() => client ?? createHyllaClient(), [client]);
  // The read is one function per scope, and the focus is read when it runs:
  // a new focus is a new version of the same read, so the last drawing stays
  // until its answer comes.
  const focusRef = useRef(focus);
  focusRef.current = focus;
  const picked = focus !== null;
  const read = useMemo(() => {
    if (scopeKey === null || !picked) return null;
    const at = JSON.parse(scopeKey) as Scope;
    return async () => {
      const centre = focusRef.current;
      if (centre === null) return null;
      return api.flowView({
        scope: at,
        request: {
          focus: centre,
          mode: "calls",
          hops_up: HOPS,
          hops_down: HOPS,
        },
      });
    };
  }, [api, scopeKey, picked]);
  // A head stored again with the same values moves nothing.
  const headKey =
    head === null
      ? ""
      : `${head.node_count}/${head.edge_count}/${head.max_snapshot}`;
  const flow = useFlowRead(
    read,
    CODE_FLOW_READ_WORDS,
    CODE_FLOW_MAPPING,
    JSON.stringify([headKey, focus]),
  );

  const onSelect = useCallback(
    (id: string | null) => {
      own.current = id;
      select(id);
    },
    [select],
  );
  const onOpen = useCallback(
    (id: string) => {
      own.current = id;
      select(id);
      setFocus(id);
    },
    [select],
  );

  const line = scope === null ? NO_SCOPE : focus === null ? PICK_A_NODE : null;
  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="graph-code-flow">
      {line !== null ? (
        <p className="px-4 py-2 text-body text-muted-foreground" role="status">
          {line}
        </p>
      ) : (
        <FlowPane
          flow={flow}
          words={CODE_FLOW_WORDS}
          label="Code flow"
          direction={direction}
          onDirectionChange={setDirection}
          onOpen={onOpen}
          onSelect={onSelect}
          selected={selection}
        />
      )}
    </div>
  );
}
