// @vitest-environment jsdom

import type {
  GraphStep,
  GraphStepQuery,
  HyllaClient,
  StepDirection,
  StepRelation,
} from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StepWalk } from "./StepWalk";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const SCOPE = "Corpus" as const;

/** A page that reached `names` from `start`, by `verb` (null: containment). */
function page(
  start: string,
  names: readonly string[],
  verb: string | null,
  more: Partial<GraphStep> = {},
): GraphStep {
  return {
    items: names.map((name) => ({
      start,
      id: `id/${name}`,
      kind: "code.function_item",
      name,
      family: verb === null ? "contains" : "depends_on",
      verb,
    })),
    missing_ends: [],
    left_out: 0,
    left_out_verbs: [],
    missing_starts: [],
    limit: 100,
    next_cursor: null,
    truncated: false,
    ...more,
  };
}

type Answers = Record<`${StepDirection} ${StepRelation}`, GraphStep>;

/** A client whose step answers by direction and relation, and records each query. */
function stepClient(answers: Answers) {
  const graphStep = vi.fn((query: GraphStepQuery) => {
    const { direction, relation } = query.request;
    return Promise.resolve(answers[`${direction} ${relation}`]);
  });
  return { client: { graphStep } as unknown as HyllaClient, graphStep };
}

const ANSWERS: Answers = {
  "up contains": page("id/f", ["file"], null),
  "up depends": page("id/f", ["caller"], "calls"),
  "down contains": page("id/f", ["inner"], null),
  "down depends": page("id/f", ["callee"], "calls"),
};

async function renderWalk(client: HyllaClient, onSelect = vi.fn()) {
  await act(async () => {
    render(
      <StepWalk
        client={client}
        scope={SCOPE}
        id="id/f"
        touch={false}
        onSelect={onSelect}
      />,
    );
  });
  return onSelect;
}

/** The names a list shows, by its test id. */
function names(list: string): string[] {
  return within(screen.getByTestId(`step-walk-${list}`))
    .queryAllByRole("button")
    .map((row) => row.getAttribute("data-node-id") ?? "")
    .filter((id) => id !== "");
}

afterEach(cleanup);

describe("StepWalk", () => {
  it("reads each of the four lists from the core, one hop from the node", async () => {
    const { client, graphStep } = stepClient(ANSWERS);
    await renderWalk(client);
    for (const [list, want] of [
      ["parents", ["id/file"]],
      ["dependents", ["id/caller"]],
      ["children", ["id/inner"]],
      ["dependencies", ["id/callee"]],
    ] as const) {
      expect(names(list), list).toEqual(want);
    }
    const asked = graphStep.mock.calls.map(([query]) => [
      query.scope,
      query.request.starts,
      query.request.direction,
      query.request.relation,
      query.request.after,
    ]);
    expect(asked).toEqual([
      [SCOPE, ["id/f"], "up", "contains", undefined],
      [SCOPE, ["id/f"], "up", "depends", undefined],
      [SCOPE, ["id/f"], "down", "contains", undefined],
      [SCOPE, ["id/f"], "down", "depends", undefined],
    ]);
  });

  it("walks on: a row selects the node it names", async () => {
    const { client } = stepClient(ANSWERS);
    const onSelect = await renderWalk(client);
    fireEvent.click(
      within(screen.getByTestId("step-walk-dependencies")).getByRole("button", {
        name: /callee/,
      }),
    );
    expect(onSelect).toHaveBeenCalledWith("id/callee");
  });

  it("names a missing link end, counts left-out packages, and reads the next page on More", async () => {
    const { client, graphStep } = stepClient({
      ...ANSWERS,
      "down depends": page("id/f", ["callee"], "calls", {
        missing_ends: [
          {
            start: "id/f",
            id: "id/ghost",
            family: "depends_on",
            verb: "imports",
          },
        ],
        left_out: 2,
        next_cursor: "step:0:9",
        truncated: true,
      }),
    });
    await renderWalk(client);
    const list = screen.getByTestId("step-walk-dependencies");
    expect(list.textContent).toContain("id/ghost");
    expect(list.textContent).toContain("2 package");

    graphStep.mockImplementationOnce(() =>
      Promise.resolve(page("id/f", ["later"], "calls")),
    );
    await act(async () => {
      fireEvent.click(within(list).getByRole("button", { name: /More/ }));
    });
    const last = graphStep.mock.calls[graphStep.mock.calls.length - 1]?.[0];
    expect(last?.request.after).toBe("step:0:9");
    expect(last?.request.direction).toBe("down");
    expect(last?.request.relation).toBe("depends");
    expect(names("dependencies")).toEqual(["id/callee", "id/later"]);
    expect(within(list).queryByRole("button", { name: /More/ })).toBeNull();
  });

  it("counts the depends_on edges of other verbs the core left out", async () => {
    const { client } = stepClient({
      ...ANSWERS,
      "down depends": page("id/f", ["callee"], "calls", {
        left_out_verbs: [
          { verb: "cites", edges: 1 },
          { verb: "links-to", edges: 3 },
        ],
      }),
    });
    await renderWalk(client);
    const list = screen.getByTestId("step-walk-dependencies");
    expect(list.textContent).toContain(
      "Not shown: 1 cites edge, 3 links-to edges",
    );
    expect(
      screen.getByTestId("step-walk-dependents").textContent,
    ).not.toContain("Not shown");
  });

  it("shows a refused read in words, in its own list", async () => {
    const { client, graphStep } = stepClient(ANSWERS);
    graphStep.mockImplementationOnce(() =>
      Promise.reject(new Error("graph step: refused")),
    );
    await renderWalk(client);
    expect(screen.getByTestId("step-walk-parents").textContent).toContain(
      "graph step: refused",
    );
    expect(names("children")).toEqual(["id/inner"]);
  });
});
