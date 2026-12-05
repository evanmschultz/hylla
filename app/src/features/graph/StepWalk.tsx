/**
 * The walk of the graph by hand, read by the core: from one node, left is up
 * (its parents and what depends on it) and right is down (its children and
 * what it depends on). Each of the four lists is one core step
 * (`graphStep`), so what it shows never depends on what the canvas has
 * loaded. A row selects the node it names, so a click walks on.
 *
 * Nothing is cut silently: a list with more rows offers More, which reads the
 * next page; a link end ingest wrote no node for is named; package and lock
 * file nodes the core leaves out are counted, and so are the `depends_on`
 * edges whose verb a dependency list does not follow, by verb.
 */

import type {
  GraphStep,
  GraphStepItem,
  GraphStepLeftOutVerb,
  GraphStepMissingEnd,
  HyllaClient,
  NodeId,
  Scope,
  StepDirection,
  StepRelation,
} from "@/lib/hylla";
import * as React from "react";

/** One list of the walk: its direction, its relation and its name. */
interface StepListSpec {
  readonly key: string;
  readonly title: string;
  readonly direction: StepDirection;
  readonly relation: StepRelation;
}

const UP: readonly StepListSpec[] = [
  { key: "parents", title: "Parents", direction: "up", relation: "contains" },
  {
    key: "dependents",
    title: "Dependents",
    direction: "up",
    relation: "depends",
  },
];

const DOWN: readonly StepListSpec[] = [
  {
    key: "children",
    title: "Children",
    direction: "down",
    relation: "contains",
  },
  {
    key: "dependencies",
    title: "Dependencies",
    direction: "down",
    relation: "depends",
  },
];

/** What one list holds after the pages read so far. */
interface ListState {
  readonly items: readonly GraphStepItem[];
  readonly missing: readonly GraphStepMissingEnd[];
  readonly leftOut: number;
  readonly leftOutVerbs: readonly GraphStepLeftOutVerb[];
  readonly next: string | null;
  readonly status: "loading" | "ready" | "error";
  readonly error: string | null;
}

const LOADING: ListState = {
  items: [],
  missing: [],
  leftOut: 0,
  leftOutVerbs: [],
  next: null,
  status: "loading",
  error: null,
};

function withPage(state: ListState, page: GraphStep): ListState {
  return {
    items: [...state.items, ...page.items],
    missing: [...state.missing, ...page.missing_ends],
    leftOut: state.leftOut + page.left_out,
    leftOutVerbs: [...state.leftOutVerbs, ...page.left_out_verbs],
    next: page.next_cursor,
    status: "ready",
    error: null,
  };
}

function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

interface StepListProps {
  spec: StepListSpec;
  client: HyllaClient;
  scope: Scope;
  id: NodeId;
  touch: boolean;
  onSelect: (id: NodeId) => void;
}

/** One list: its first page on mount and on a new node, the next on More. */
function StepList({
  spec,
  client,
  scope,
  id,
  touch,
  onSelect,
}: StepListProps): React.ReactElement {
  const [state, setState] = React.useState<ListState>(LOADING);
  /** Bumped on each new node, so a late page of the last one never lands. */
  const generation = React.useRef(0);
  const { direction, relation } = spec;

  const read = React.useCallback(
    async (after: string | null, base: ListState) => {
      const mine = generation.current;
      try {
        const page = await client.graphStep({
          scope,
          request: {
            starts: [id],
            direction,
            relation,
            ...(after === null ? {} : { after }),
          },
        });
        if (generation.current === mine) setState(withPage(base, page));
      } catch (err: unknown) {
        if (generation.current === mine)
          setState({ ...base, status: "error", error: describeError(err) });
      }
    },
    [client, scope, id, direction, relation],
  );

  React.useEffect(() => {
    generation.current += 1;
    setState(LOADING);
    void read(null, LOADING);
    return () => {
      generation.current += 1;
    };
  }, [read]);

  const more = () => {
    if (state.next === null) return;
    const base = { ...state, status: "loading" as const };
    setState(base);
    void read(state.next, base);
  };

  const row = `${touch ? "min-h-11" : ""} w-full break-words rounded-sm px-2 py-1 text-left text-body hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring`;
  return (
    <div data-testid={`step-walk-${spec.key}`}>
      <h4 className="mb-1 text-small text-muted-foreground">
        {spec.title}
        {state.status === "ready"
          ? ` (${state.items.length}${state.next === null ? "" : "+"})`
          : ""}
      </h4>
      <ul>
        {state.items.map((item) => (
          <li key={`${item.start}:${item.id}:${item.verb ?? ""}`}>
            <button
              type="button"
              className={row}
              data-node-id={item.id}
              onClick={() => onSelect(item.id)}
            >
              {item.verb !== null && (
                <span className="text-muted-foreground">{item.verb} </span>
              )}
              {item.name}
            </button>
          </li>
        ))}
      </ul>
      {state.missing.length > 0 && (
        <p className="break-all text-small text-muted-foreground">
          {state.missing.length} link{" "}
          {state.missing.length === 1 ? "end has" : "ends have"} no node:{" "}
          {state.missing.map((end) => end.id).join(", ")}
        </p>
      )}
      {state.leftOut > 0 && (
        <p className="text-small text-muted-foreground">
          {state.leftOut} package or lock file{" "}
          {state.leftOut === 1 ? "node" : "nodes"} left out
        </p>
      )}
      {state.leftOutVerbs.length > 0 && (
        <p className="text-small text-muted-foreground">
          Not shown:{" "}
          {state.leftOutVerbs
            .map(
              ({ verb, edges }) =>
                `${edges} ${verb} ${edges === 1 ? "edge" : "edges"}`,
            )
            .join(", ")}
        </p>
      )}
      {state.status === "loading" && (
        <p role="status" className="text-small text-muted-foreground">
          Reading…
        </p>
      )}
      {state.status === "error" && (
        <p className="text-small text-destructive">{state.error}</p>
      )}
      {state.status === "ready" && state.next !== null && (
        <button type="button" className={row} onClick={more}>
          More
        </button>
      )}
    </div>
  );
}

export interface StepWalkProps {
  client: HyllaClient;
  scope: Scope;
  /** The node the walk starts from: the selection. */
  id: NodeId;
  /** Rows a finger presses: at least 44 px high. */
  touch: boolean;
  /** Selects a node a row names. */
  onSelect: (id: NodeId) => void;
}

/** The four lists of the walk, up on the left and down on the right. */
export function StepWalk(props: StepWalkProps): React.ReactElement {
  const group = (title: string, specs: readonly StepListSpec[]) => (
    <div className="flex min-w-0 flex-1 flex-col gap-2">
      <h3 className="text-section text-muted-foreground">{title}</h3>
      {specs.map((spec) => (
        <StepList key={spec.key} spec={spec} {...props} />
      ))}
    </div>
  );
  return (
    <section
      aria-label="Walk the graph"
      data-testid="step-walk"
      className="flex gap-3"
    >
      {group("← Up", UP)}
      {group("Down →", DOWN)}
    </section>
  );
}
