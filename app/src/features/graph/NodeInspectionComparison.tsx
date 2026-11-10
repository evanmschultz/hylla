import { Button } from "@/components/ui/button";
import { useCallback, useMemo, useState } from "react";
import { GraphCanvas } from "./GraphCanvas";
import {
  comparisonLinks,
  comparisonNodes,
  comparisonView,
  type Direction,
  inspectChain,
  type Steps,
} from "./inspectionComparisonData";
import { useGraphStore } from "./store";
import { toGraphology } from "./toGraphology";
import { useFold } from "./useFold";

export default function NodeInspectionComparison() {
  const [option, setOption] = useState<"rail" | "tray">("rail");
  const [direction, setDirection] = useState<Direction>("dependencies");
  const [steps, setSteps] = useState<Steps>("all");
  const [ready, setReady] = useState(false);
  const selection = useGraphStore((state) => state.selection);
  const select = useGraphStore((state) => state.select);
  const graph = useMemo(() => toGraphology(comparisonView), []);
  const fold = useFold(graph);
  const onReady = useCallback(() => setReady(true), []);
  const selectedFold = useMemo(
    () => ({ canFold: false, isFolded: false, toggle: () => {} }),
    [],
  );
  const node = comparisonNodes.find((item) => item.id === selection);
  const chain = useMemo(
    () => inspectChain(selection ?? "goal", direction, steps),
    [selection, direction, steps],
  );
  const connected = comparisonLinks.filter(
    (link) => link.from === selection || link.to === selection,
  );

  return (
    <div
      className="relative flex h-dvh min-h-0 flex-col overflow-hidden bg-background text-foreground"
      data-testid="node-inspection-comparison"
    >
      <header className="shrink-0 space-y-2 border-b border-border p-3">
        <h1 className="text-section">Node inspection · browser preview only</h1>
        <p className="text-small text-muted-foreground">
          Illustrative six-node example. Not corpus or board evidence. No
          recorded times.
        </p>
        <fieldset
          className="flex min-w-0 flex-wrap gap-2"
          aria-label="Inspection layout"
        >
          <Button
            variant="outline"
            aria-pressed={option === "rail"}
            onClick={() => setOption("rail")}
          >
            A · Side rail
          </Button>
          <Button
            variant="outline"
            aria-pressed={option === "tray"}
            onClick={() => setOption("tray")}
          >
            B · Bottom tray
          </Button>
        </fieldset>
      </header>
      <div className="relative min-h-0 flex-1">
        {/* A stable full-size canvas keeps its camera when the inspector changes shape. */}
        <GraphCanvas
          graph={graph}
          fold={fold}
          selectedFold={selectedFold}
          onReady={onReady}
          inspectionComparison
        />
        <p className="sr-only" role="status">
          Renderer {ready ? "ready" : "loading"}
        </p>
      </div>
      <section
        aria-label="Node inspection"
        data-layout={option}
        className={
          option === "rail"
            ? "absolute top-40 right-0 bottom-0 z-30 w-[70%] overflow-y-auto border-l border-border bg-popover p-3 text-popover-foreground md:w-80"
            : "absolute inset-x-0 bottom-0 z-30 h-[42%] overflow-y-auto border-t border-border bg-popover p-3 text-popover-foreground md:h-[28%]"
        }
      >
        <div
          className={
            option === "tray" ? "grid gap-4 md:grid-cols-3" : "space-y-4"
          }
        >
          <div>
            <h2 className="text-section">{node?.name ?? "Choose a node"}</h2>
            {node ? (
              <>
                <p className="text-small text-muted-foreground">
                  {node.kind} · {node.id}
                </p>
                <p className="mt-2 text-body">{node.detail}</p>
                <Button variant="ghost" onClick={() => select(null)}>
                  Clear selection
                </Button>
              </>
            ) : (
              <p className="text-body">
                Pick a graph node or use the list below.
              </p>
            )}
            <details className="mt-2">
              <summary className="cursor-pointer py-2 text-label">
                All nodes · {comparisonNodes.length}
              </summary>
              <ul>
                {comparisonNodes.map((item) => (
                  <li key={item.id}>
                    <Button
                      variant="ghost"
                      className="h-auto min-h-(--touch-target) w-full justify-start whitespace-normal text-left"
                      aria-pressed={selection === item.id}
                      onClick={() => select(item.id)}
                    >
                      {item.kind}: {item.name}
                    </Button>
                  </li>
                ))}
              </ul>
            </details>
          </div>
          <div className="space-y-2">
            <h3 className="text-section">Follow the chain</h3>
            <label className="block text-label">
              Direction
              <select
                className="mt-1 block min-h-11 w-full rounded-sm border border-border bg-background px-2 text-foreground focus-visible:outline-2 focus-visible:outline-ring"
                value={direction}
                onChange={(event) =>
                  setDirection(event.target.value as Direction)
                }
              >
                <option value="children">Child work</option>
                <option value="dependencies">Dependencies →</option>
                <option value="dependants">← Dependants</option>
              </select>
            </label>
            <fieldset aria-label="Chain steps" className="flex min-w-0 gap-2">
              {([1, 2, "all"] as const).map((value) => (
                <Button
                  key={value}
                  variant="outline"
                  aria-pressed={steps === value}
                  onClick={() => setSteps(value)}
                >
                  {value === "all" ? "All" : value}
                </Button>
              ))}
            </fieldset>
            <p className="text-small text-muted-foreground">
              {node ? `From ${node.name}` : "Preview from the goal"}. References
              and waits are separate.
            </p>
            <ol aria-label="Chain nodes">
              {[...chain].map(([id, distance]) => {
                const peer = comparisonNodes.find((item) => item.id === id);
                return (
                  <li key={id}>
                    <Button
                      variant="ghost"
                      className="h-auto min-h-(--touch-target) w-full justify-start whitespace-normal text-left"
                      onClick={() => select(id)}
                    >
                      {distance} · {peer?.kind}: {peer?.name}
                    </Button>
                  </li>
                );
              })}
            </ol>
            {chain.size === 0 ? (
              <p className="text-body">No nodes in this direction.</p>
            ) : null}
          </div>
          <div>
            <h3 className="text-section">
              Connected nodes · {connected.length}
            </h3>
            <ul aria-label="Connected nodes">
              {connected.map((link) => {
                const id = link.from === selection ? link.to : link.from;
                const peer = comparisonNodes.find((item) => item.id === id);
                return (
                  <li
                    key={`${link.from}:${link.to}`}
                    className="border-b border-border py-1"
                  >
                    <Button
                      variant="ghost"
                      className="h-auto min-h-(--touch-target) w-full flex-col items-start whitespace-normal text-left"
                      onClick={() => select(id)}
                    >
                      <span className="text-small text-muted-foreground">
                        {link.from === selection ? "→" : "←"}{" "}
                        {link.relationship}
                      </span>
                      <span>
                        {peer?.kind}: {peer?.name}
                      </span>
                    </Button>
                  </li>
                );
              })}
            </ul>
            {!node ? (
              <p className="text-body">
                Select a node to read its connections.
              </p>
            ) : null}
          </div>
        </div>
      </section>
    </div>
  );
}
