/**
 * The graph pane's flow: the nodes one node links to by the chosen edges,
 * one hop each way, read by `flowView` and drawn by {@link FlowPane}.
 *
 * The focus and the selection are two things. The focus is the node the flow
 * is centred on; the selection is the store's, which the info box shows. On
 * mount the selection is the focus. A click on a box selects it and keeps the
 * focus; going in (Enter, or a double click) centres the flow on the box,
 * with one new read, while the last drawing stays on screen. A node picked
 * outside the pane (a search hit, a row of the info box) is a new focus, also
 * when it is the selection already, and a new scope drops the focus: its
 * nodes are others.
 * The pane keeps its own pin. A box selected here is a new selection, so the
 * map's pin goes with the old one, as after any pick off the map.
 *
 * The mode says which edges the flow follows: calls, every dependency verb,
 * or containment. It is kept on this device, and a new mode is one new read
 * around the same focus while the last drawing stays. Each answer carries
 * the mode it was read in, so its words name its own edges while a read in
 * another mode runs.
 *
 * The page names the room it gives the info box beside the pane by `room`,
 * so a box selected under the room as it opens is brought into view. While
 * a new focus is still to be read, its drawing comes at its own home, so
 * the room moves nothing until then.
 *
 * The flow reads again when the graph's head moves. With no scope yet, or
 * no node picked, one line says so and nothing is read.
 *
 * The strip under a narrow drawing offers to open the selected box's source,
 * as the info box does, when the node is part of a file.
 */

import { Button } from "@/components/ui/button";
import { CodeFlowModeChoice } from "@/features/flow/CodeFlowModeChoice";
import {
  FlowPane,
  type FlowPaneWords,
  type GoIn,
} from "@/features/flow/FlowPane";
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
  type CodeFlowMode,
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
import { useGraphFlowDirection, useGraphFlowMode } from "./useGraphPaneLayout";
import { useNodeSourceAction } from "./useOpenNodeSource";

export const PICK_A_NODE =
  "Pick a node to trace its flow: search for it, or pick it in the Graph layout.";
export const NO_SCOPE =
  "The graph's scope is not known yet, so there is no flow to read.";
export const MISSING_NODE = "The picked node is not in the graph at this time.";
export const NO_NODES = "There are no nodes here to show.";
/** Said under the status when a Calls answer holds the focus, no call, and
 * no cut. The core leaves out a call to a node absent at the pinned time, so
 * the line speaks of the graph, not of what is stored. */
export const NO_CALLS = "No calls to or from this node are in the graph.";
/** Said while the kept mode is read: no mode is known yet. */
export const READING_MODE: FlowReadWords = {
  none: PICK_A_NODE,
  loading: "Reading the node's flow…",
  failed: "Could not read the node's flow",
};

/** Each mode's read words; one object a mode, so a read's words stay put. */
export const CODE_FLOW_READ_WORDS: Readonly<
  Record<CodeFlowMode, FlowReadWords>
> = {
  calls: {
    none: PICK_A_NODE,
    loading: "Reading the node's calls…",
    failed: "Could not read the node's calls",
  },
  deps: {
    none: PICK_A_NODE,
    loading: "Reading the node's dependencies…",
    failed: "Could not read the node's dependencies",
  },
  contains: {
    none: PICK_A_NODE,
    loading: "Reading what contains the node and what it contains…",
    failed: "Could not read what contains the node and what it contains",
  },
};

export const CODE_FLOW_WORDS: FlowPaneWords = {
  ...CODE_NOUNS,
  layingOut: "Laying out the nodes…",
  layoutFailed: "Could not lay out the nodes",
};

/** One answer, with the mode it was read in. */
export interface CodeFlowAnswer {
  readonly mode: CodeFlowMode;
  readonly flow: CodeFlow;
}

/** No choice of the caller's changes the mapping, so its key never moves:
 * the mode an answer is said in travels with the answer. */
export const CODE_FLOW_MAPPING: FlowMapping<CodeFlowAnswer> = {
  key: () => "code",
  state: (answer) => {
    if (answer === null || answer.flow.missing_focus)
      return { state: "missing", words: MISSING_NODE };
    const { mode, flow } = answer;
    if (flow.nodes.length === 0) return { state: "empty", words: NO_NODES };
    const leftOut = codeFlowLeftOut(flow, mode);
    // In Calls every edge of the answer is a call; a cut may hide some.
    const noCalls =
      mode === "calls" &&
      flow.edges.length === 0 &&
      leftOut.length === 0 &&
      flow.truncation.capped_hubs.length === 0;
    return {
      state: "ready",
      input: fromCodeFlow(flow),
      leftOut,
      error: null,
      ...(noCalls ? { note: NO_CALLS } : {}),
      kinds: [...new Set(flow.nodes.map((node) => node.kind))].sort(),
    };
  },
};

/** How far the flow walks each way. */
const HOPS = 1;

/**
 * The strip's Open source for the selected box: the info box's offer, its
 * states and its words, shown once the node's detail says it is part of a
 * file.
 */
function StripOpenSource({
  id,
  client,
}: {
  readonly id: string;
  readonly client?: HyllaClient;
}): ReactElement | null {
  const scope = useGraphStore((s) => s.scope);
  const source = useNodeSourceAction(id, client);
  const offered = source.open !== null;
  /** Whether the node is part of a file, with the node and scope read. */
  const [file, setFile] = useState<{
    for: string;
    scope: Scope;
    has: boolean;
  } | null>(null);
  useEffect(() => {
    if (!offered || scope === null) return;
    let current = true;
    (client ?? createHyllaClient()).nodeDetail(scope, id).then(
      (detail) => {
        if (current)
          setFile({ for: id, scope, has: detail.node.core.locator !== null });
      },
      // Nothing is offered for a node whose detail cannot be read; the info
      // box says why.
      () => {},
    );
    return () => {
      current = false;
    };
  }, [offered, scope, id, client]);
  if (
    source.open === null ||
    file === null ||
    file.for !== id ||
    file.scope !== scope ||
    !file.has
  )
    return null;
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size="touch"
        onClick={source.open}
        disabled={source.note?.refused === true}
        className="motion-reduce:transition-none"
        data-testid="flow-strip-open-source"
      >
        Open source
      </Button>
      {source.note !== null && (
        <p
          role="status"
          className="basis-full text-small text-muted-foreground"
          data-testid="flow-strip-no-source"
        >
          {source.note.words}
        </p>
      )}
    </>
  );
}

export function CodeFlowPane({
  client,
  store,
  touch = false,
  room = null,
  onGoInChange,
  onKindsChange,
}: {
  /** Injected client (tests); defaults to auto-detect. */
  readonly client?: HyllaClient;
  /** Where the direction and the mode are kept, as for
   * {@link useGraphFlowDirection}. */
  readonly store?: AppStore | null;
  /** Choices a finger presses: 44 px at least. */
  readonly touch?: boolean;
  /** The info box's room beside the pane, or null when it has none. */
  readonly room?: "side" | "bottom" | null;
  /** Told the way in to the selected box, for the info box's Go in. */
  readonly onGoInChange?: (goIn: GoIn | null) => void;
  /** Told the kinds of the drawn flow's nodes, as the core names them, each
   * time they change; none while nothing is drawn. */
  readonly onKindsChange?: (kinds: readonly string[]) => void;
}): ReactElement {
  const scope = useGraphStore((s) => s.scope);
  const selection = useGraphStore((s) => s.selection);
  const select = useGraphStore((s) => s.select);
  const head = useGraphStore((s) => s.head);
  const [direction, setDirection] = useGraphFlowDirection(store);
  const [mode, setMode, modeKnown] = useGraphFlowMode(store);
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
  // Each pick is an event, so a node picked from outside again is a new
  // focus even when it is the selection already. A pick made before the pane
  // mounted is not one: the pane starts on the selection.
  const nodePick = useGraphStore((s) => s.nodePick);
  const seenPick = useRef(nodePick);
  useEffect(() => {
    if (nodePick === seenPick.current) return;
    seenPick.current = nodePick;
    const mine = own.current;
    own.current = null;
    const id = nodePick?.id ?? null;
    if (id !== null && id !== mine) setFocus(id);
  }, [nodePick]);

  const api = useMemo(() => client ?? createHyllaClient(), [client]);
  // The read is one function per scope, and the focus and the mode are read
  // when it runs: a new focus or mode is a new version of the same read, so
  // the last drawing stays until its answer comes.
  const focusRef = useRef(focus);
  focusRef.current = focus;
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const picked = focus !== null;
  const read = useMemo(() => {
    if (scopeKey === null || !picked) return null;
    const at = JSON.parse(scopeKey) as Scope;
    return async (): Promise<CodeFlowAnswer | null> => {
      const centre = focusRef.current;
      if (centre === null) return null;
      const asked = modeRef.current;
      const flow = await api.flowView({
        scope: at,
        request: {
          focus: centre,
          mode: asked,
          hops_up: HOPS,
          hops_down: HOPS,
        },
      });
      return { mode: asked, flow };
    };
  }, [api, scopeKey, picked]);
  // A head stored again with the same values moves nothing.
  const headKey =
    head === null
      ? ""
      : `${head.node_count}/${head.edge_count}/${head.max_snapshot}`;
  // The first head of a scope names the graph a read already running asks
  // about, so only a head that moves after it reads again.
  const [firstHead, setFirstHead] = useState({ scope: scopeKey, key: headKey });
  if (firstHead.scope !== scopeKey || (firstHead.key === "" && headKey !== ""))
    setFirstHead({ scope: scopeKey, key: headKey });
  const headMoved = headKey === firstHead.key ? "" : headKey;
  const flow = useFlowRead(
    read,
    modeKnown ? CODE_FLOW_READ_WORDS[mode] : READING_MODE,
    CODE_FLOW_MAPPING,
    JSON.stringify([headMoved, focus, mode]),
    // Held while the kept mode is read, so no read runs in the fallback mode.
    !modeKnown,
  );

  // One text per set of kinds, so a new answer with the same kinds tells
  // nothing again.
  const kindsText =
    flow.state === "ready" ? JSON.stringify(flow.kinds ?? []) : "[]";
  useEffect(() => {
    onKindsChange?.(JSON.parse(kindsText) as string[]);
  }, [kindsText, onKindsChange]);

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
  const stripAction = useCallback(
    (id: string) => <StripOpenSource id={id} client={client} />,
    [client],
  );

  // A new focus is drawn at its own home once its read is in, so the room
  // asks no move of the drawing it replaces: the pane is told of the room
  // only when no pick from outside waits to move the focus and no read for
  // the focus is still out. A failed read keeps the last drawing, so the
  // room counts for it again.
  const outsidePick =
    nodePick !== seenPick.current &&
    nodePick !== null &&
    nodePick.id !== null &&
    nodePick.id !== own.current &&
    nodePick.id !== focus;
  const focusOut =
    flow.state === "ready" &&
    flow.error === null &&
    flow.input.focus !== null &&
    flow.input.focus !== focus;
  const paneRoom = outsidePick || focusOut ? null : room;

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
          touch={touch}
          onOpen={onOpen}
          onSelect={onSelect}
          selected={selection}
          room={paneRoom}
          onGoInChange={onGoInChange}
          stripAction={stripAction}
          choices={
            <CodeFlowModeChoice value={mode} onChange={setMode} touch={touch} />
          }
        />
      )}
    </div>
  );
}
