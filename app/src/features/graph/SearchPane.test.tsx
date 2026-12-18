// @vitest-environment jsdom

/**
 * Locks the FAILURE COPY the search pane renders.
 *
 * `useSearch` stopped emitting one string and started emitting four fields, and
 * a pane that silently dropped `next` — the only line telling the reader what to
 * DO — would still pass every wire-level suite. Asserted through
 * `[data-tone="error"]` / `[role="alert"]`, never console output,
 * and on the RENDERED TEXT, because that is what the person typing sees.
 */

import type { SearchHit, SearchLimited } from "@/lib/hylla";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { graphIgnoresKey } from "./GraphCanvas";
import { GraphLayoutProvider, graphLayoutFor } from "./graphLayout";
import { nearestInView, SearchPane } from "./SearchPane";
import { useGraphStore } from "./store";
import { SEARCH_DEBOUNCE_MS } from "./useSearch";

// React only honours `act` when the environment declares itself a test one;
// without this every state flush warns and the assertions read stale DOM.
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

/**
 * The desktop behind Hylla's own client, at the true boundary: Tauri's IPC
 * mock answers `hylla_search` with `hits`, or refuses it with `refusal`, the
 * words the desktop's command returns. The pane, its search runner and the
 * client run for real. Any other command is refused, so a pane that starts
 * asking for something new fails loud.
 */
function desktop(answer: {
  hits?: SearchHit[];
  refusal?: string;
  limited?: SearchLimited;
}): void {
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd !== "hylla_search") throw `the test's desktop has no ${cmd}`;
    if (answer.refusal !== undefined) throw answer.refusal;
    return {
      items: answer.hits ?? [],
      next_cursor: null,
      truncated: false,
      ...(answer.limited === undefined ? {} : { limited: answer.limited }),
    };
  });
}

/** Types a query and lets the runner's debounce plus its rejection settle. */
async function searchFor(text: string): Promise<HTMLElement> {
  render(<SearchPane focusNode={() => true} />);
  await act(async () => {
    fireEvent.change(screen.getByLabelText("Search query"), {
      target: { value: text },
    });
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
  });
  return screen.getByTestId("search-error");
}

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("SearchPane failure copy", () => {
  it("renders title, cause and action, with the wire text behind a disclosure", async () => {
    vi.useFakeTimers();
    const refusal = "the corpus database could not be opened";
    desktop({ refusal });

    const alert = await searchFor("SearchRunner");

    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    // The desktop answered, so the pane never says it could not be reached.
    expect(alert.textContent).toContain("Search was refused");
    expect(alert.textContent).toContain("refused the search");
    expect(alert.textContent).toContain("Technical detail below says why.");
    expect(alert.textContent).not.toContain("could not reach");
    expect(alert.textContent).not.toContain("Restart");
    // Jargon is kept, but never first: it lives inside the disclosure.
    const detail = screen.getByTestId("search-error-detail");
    expect(detail.textContent).toBe(refusal);
    expect(detail.closest("[hidden]")).not.toBeNull();
    fireEvent.click(within(alert).getByText("Technical detail"));
    expect(detail.closest("[hidden]")).toBeNull();
  });

  it("names the unreachable backend rather than the transport verb", async () => {
    vi.useFakeTimers();
    // No desktop: the browser build reaches Hylla over the network, and the
    // network refuses, as a stopped Hylla does.
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("Failed to fetch");
      }),
    );

    const alert = await searchFor("anything");

    expect(alert.textContent).toContain("Can't reach Hylla");
    expect(alert.textContent).toContain("Check it is running");
    expect(screen.getByTestId("search-error-detail").textContent).toBe(
      "request to /search failed",
    );
  });
});

describe("SearchPane limited mark", () => {
  it("says in one line that the answer is limited, with the cause and the count", async () => {
    vi.useFakeTimers();
    const message =
      "The meaning search could not run (this store serves no vectors). These are keyword hits. 3 nodes have no vector to search by.";
    desktop({
      hits: [
        {
          id: "local/m@main/src/a.rs/alpha",
          name: "alpha",
          kind: "code.function_item",
          language: null,
          score: 1,
        },
      ],
      limited: {
        reason: "meaning-search-failed",
        kind: "no-vectors",
        cause: "this store serves no vectors",
        message,
        not_embedded_yet: 3,
      },
    });

    render(<SearchPane focusNode={() => true} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "alpha" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });

    const line = screen.getByTestId("search-limited");
    expect(line.getAttribute("role")).toBe("status");
    expect(line.textContent).toBe(message);
    expect(line.textContent).toContain("3 nodes");
    expect(screen.getAllByTestId("search-hit")).toHaveLength(1);
  });

  it("shows no limited line for an answer that carries no mark", async () => {
    vi.useFakeTimers();
    desktop({ hits: [] });
    render(<SearchPane focusNode={() => true} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "alpha" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });
    expect(screen.getByTestId("search-empty")).toBeTruthy();
    expect(screen.queryByTestId("search-limited")).toBeNull();
  });
});

describe("SearchPane hit location", () => {
  it("shows a parent whose name holds '/' whole, and never splits a hit's own name", async () => {
    vi.useFakeTimers();
    const hit = (id: string, name: string): SearchHit => ({
      id,
      name,
      kind: "code.function_definition",
      language: null,
      score: 1,
    });
    desktop({
      hits: [
        hit('local/m@main/ambient.d.ts/anonymous/"pkg%2Fsub"/helper', "helper"),
        hit("local/m@main/src/frac.ts/num/Frac/a%2Fb", "a/b"),
      ],
    });

    render(<SearchPane focusNode={() => true} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "helper" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });

    const wheres = screen.getAllByTestId("search-hit-where");
    const parts = wheres.map((w) =>
      Array.from(w.children).map((c) => c.textContent),
    );
    expect(parts).toEqual([
      ["ambient.d.ts/anonymous/", '"pkg/sub"'],
      ["src/frac.ts/num/", "Frac"],
    ]);
    const rows = screen.getAllByTestId("search-hit");
    expect(rows[1].getAttribute("aria-label")).toBe(
      "a/b, code.function_definition, in src/frac.ts/num/Frac",
    );
  });
});

describe("Esc in the search box", () => {
  it("clears a query first, then reaches the graph, which steps back", async () => {
    desktop({ hits: [] });
    render(<SearchPane focusNode={() => true} />);
    const box = screen.getByLabelText("Search query") as HTMLInputElement;
    await act(async () => {
      fireEvent.change(box, { target: { value: "abc" } });
    });
    // fireEvent answers false when a handler took the key.
    let reached = true;
    await act(async () => {
      reached = fireEvent.keyDown(box, { key: "Escape" });
    });
    expect(reached).toBe(false);
    expect(box.value).toBe("");
    await act(async () => {
      reached = fireEvent.keyDown(box, { key: "Escape" });
    });
    expect(reached).toBe(true);
    expect(graphIgnoresKey({ key: "Escape" }, box)).toBe(false);
  });

  it("leaves an Esc that ends a text composition to the composition", async () => {
    desktop({ hits: [] });
    render(<SearchPane focusNode={() => true} />);
    const box = screen.getByLabelText("Search query") as HTMLInputElement;
    await act(async () => {
      fireEvent.change(box, { target: { value: "abc" } });
    });
    let reached = false;
    await act(async () => {
      reached = fireEvent.keyDown(box, { key: "Escape", isComposing: true });
    });
    expect(reached).toBe(true);
    expect(box.value).toBe("abc");
    await act(async () => {
      reached = fireEvent.keyDown(box, { key: "Escape", keyCode: 229 });
    });
    expect(reached).toBe(true);
    expect(box.value).toBe("abc");
    for (const target of [box, document.body]) {
      expect(
        graphIgnoresKey({ key: "Escape", isComposing: true }, target),
      ).toBe(true);
      expect(graphIgnoresKey({ key: "Escape", keyCode: 229 }, target)).toBe(
        true,
      );
    }
  });

  it("leaves the graph's other keys to the typing", () => {
    desktop({ hits: [] });
    render(<SearchPane focusNode={() => true} />);
    const box = screen.getByLabelText("Search query");
    for (const key of ["p", "f", "Enter", "ArrowLeft"])
      expect(graphIgnoresKey({ key }, box)).toBe(true);
    const other = document.createElement("input");
    document.body.append(other);
    expect(graphIgnoresKey({ key: "Escape" }, other)).toBe(true);
    other.remove();
    expect(graphIgnoresKey({ key: "Escape" }, document.body)).toBe(false);
  });
});

describe("a search pick", () => {
  const hit = (id: string, name: string, kind: string): SearchHit => ({
    id,
    name,
    kind,
    language: null,
    score: 1,
  });
  const FILE = "local/m@main/src/hub.rs";
  const DRAWN = `${FILE}/handler_7`;
  const UNDRAWN = `${FILE}/#slot/anchor_3`;

  afterEach(() => {
    useGraphStore.setState({ view: null, selection: null, pinned: false });
  });

  async function searchWith(focusNode: (id: string) => boolean) {
    vi.useFakeTimers();
    desktop({
      hits: [
        hit(DRAWN, "handler_7", "code.function_item"),
        hit(UNDRAWN, "anchor_3", "SlotAnchor"),
      ],
    });
    useGraphStore.setState({
      view: {
        nodes: [
          { id: FILE, name: "src/hub.rs", kind: "file.Source" },
          { id: DRAWN, name: "handler_7", kind: "code.function_item" },
        ],
      } as never,
    });
    render(<SearchPane focusNode={focusNode} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "anchor" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });
  }

  it("that lands on its node closes the list, so it covers nothing; focus opens it again", async () => {
    const focusNode = vi.fn(() => true);
    await searchWith(focusNode);
    const row = screen
      .getAllByTestId("search-hit")
      .find((el) => el.dataset.nodeId === DRAWN);
    if (row === undefined) throw new Error("no drawn hit");
    fireEvent.click(row);
    expect(focusNode).toHaveBeenCalledWith(DRAWN);
    expect(useGraphStore.getState().selection).toBe(DRAWN);
    expect(screen.queryByTestId("search-results")).toBeNull();
    fireEvent.focus(screen.getByLabelText("Search query"));
    expect(screen.getByTestId("search-results")).toBeTruthy();
  });

  it("of a hit the view does not draw selects the part holding it and says so", async () => {
    const focusNode = vi.fn(() => true);
    await searchWith(focusNode);
    const row = screen
      .getAllByTestId("search-hit")
      .find((el) => el.dataset.nodeId === UNDRAWN);
    if (row === undefined) throw new Error("no undrawn hit");
    fireEvent.click(row);
    expect(focusNode).toHaveBeenCalledWith(FILE);
    expect(useGraphStore.getState().selection).toBe(FILE);
    // The list closes as after any pick; a line under the field says why
    // another node is selected.
    expect(screen.queryByTestId("search-results")).toBeNull();
    const note = screen.getByTestId("search-pick-note");
    expect(note.textContent).toContain("Not drawn in this view");
    expect(note.textContent).toContain("showing src/hub.rs");
    // The line goes once the selection moves on.
    act(() => useGraphStore.setState({ selection: DRAWN }));
    expect(screen.queryByTestId("search-pick-note")).toBeNull();
  });

  it("of a hit nothing in the view holds closes the list and says nothing is drawn", async () => {
    const focusNode = vi.fn(() => false);
    await searchWith(focusNode);
    useGraphStore.setState({ view: { nodes: [] } as never });
    const row = screen
      .getAllByTestId("search-hit")
      .find((el) => el.dataset.nodeId === UNDRAWN);
    if (row === undefined) throw new Error("no undrawn hit");
    fireEvent.click(row);
    expect(screen.queryByTestId("search-results")).toBeNull();
    expect(screen.getByTestId("search-pick-note").textContent).toContain(
      "Not drawn in this view",
    );
  });

  it("with no canvas to show it on, selects the hit itself and says nothing", async () => {
    await searchWith(() => true);
    cleanup();
    render(<SearchPane />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "anchor" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });
    const row = screen
      .getAllByTestId("search-hit")
      .find((el) => el.dataset.nodeId === UNDRAWN);
    if (row === undefined) throw new Error("no undrawn hit");
    fireEvent.click(row);
    expect(useGraphStore.getState().selection).toBe(UNDRAWN);
    expect(screen.queryByTestId("search-results")).toBeNull();
    expect(screen.queryByTestId("search-pick-note")).toBeNull();
  });

  it("list closes when a press lands outside the box", async () => {
    await searchWith(() => true);
    expect(screen.getByTestId("search-results")).toBeTruthy();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByTestId("search-results")).toBeNull();
  });

  it("list closes when focus leaves the field and the list, and stays while it moves between them", async () => {
    await searchWith(() => true);
    const field = screen.getByLabelText("Search query");
    const row = screen.getAllByTestId("search-hit")[0];
    fireEvent.blur(field, { relatedTarget: row });
    expect(screen.getByTestId("search-results")).toBeTruthy();
    const kind = screen.getByTestId("search-kind");
    fireEvent.blur(row, { relatedTarget: kind });
    expect(screen.getByTestId("search-results")).toBeTruthy();
    const outside = document.createElement("button");
    document.body.append(outside);
    fireEvent.blur(kind, { relatedTarget: outside });
    outside.remove();
    expect(screen.queryByTestId("search-results")).toBeNull();
  });

  it("list closes on Escape in the field", async () => {
    await searchWith(() => true);
    const field = screen.getByLabelText("Search query") as HTMLInputElement;
    fireEvent.keyDown(field, { key: "Escape" });
    expect(screen.queryByTestId("search-results")).toBeNull();
  });
});

describe("the nearest part of the view that holds a node", () => {
  const view = new Set(["a@main/src/x.rs", "a@main/src/x.rs/f"]);
  const has = (id: string) => view.has(id);

  it("is the node itself when the view draws it", () => {
    expect(nearestInView("a@main/src/x.rs/f", has)).toBe("a@main/src/x.rs/f");
  });

  it("is the longest id prefix the view draws", () => {
    expect(nearestInView("a@main/src/x.rs/#slot/3", has)).toBe(
      "a@main/src/x.rs",
    );
  });

  it("is null when no prefix is drawn", () => {
    expect(nearestInView("b@main/src/y.rs/g", has)).toBeNull();
    expect(nearestInView("", has)).toBeNull();
  });
});

describe("the kind filter", () => {
  const options = () =>
    [
      ...screen
        .getByTestId("search-kind")
        .querySelectorAll<HTMLOptionElement>("option"),
    ].map((o) => o.value);

  afterEach(() => {
    act(() => useGraphStore.setState({ view: null }));
  });

  it("offers in Flow only the kinds of the drawn flow and of the hits, never the map's", async () => {
    vi.useFakeTimers();
    desktop({
      hits: [
        {
          id: "a@main/x",
          name: "x",
          kind: "code.struct_item",
          language: null,
          score: 1,
        },
      ],
    });
    useGraphStore.setState({
      view: {
        nodes: [
          { id: "a@main/f", name: "f.rs", kind: "file.Source" },
          { id: "a@main/m", name: "m", kind: "code.mod_item" },
        ],
      } as never,
    });
    render(<SearchPane flowKinds={["code.function_item", "code.impl_item"]} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "x" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });
    expect(options()).toEqual([
      "__any__",
      "code.function_item",
      "code.impl_item",
      "code.struct_item",
    ]);
  });

  it("offers on the map the kinds of the view and of the hits", () => {
    desktop({ hits: [] });
    useGraphStore.setState({
      view: {
        nodes: [
          { id: "a@main/f", name: "f.rs", kind: "file.Source" },
          { id: "a@main/m", name: "m", kind: "code.mod_item" },
        ],
      } as never,
    });
    let drawn: string | null = null;
    render(
      <SearchPane
        focusNode={() => true}
        onKindChange={(kind) => {
          drawn = kind;
        }}
      />,
    );
    expect(options()).toEqual(["__any__", "code.mod_item", "file.Source"]);
    const menu = screen.getByTestId("search-kind");
    fireEvent.change(menu, { target: { value: "file.Source" } });
    expect(drawn).toBe("file.Source");
    fireEvent.change(menu, { target: { value: "__any__" } });
    expect(drawn).toBeNull();
  });

  it("drops a chosen kind the options no longer hold: the select reads Any kind and the search filters nothing", async () => {
    vi.useFakeTimers();
    const sent: (string | null)[] = [];
    mockWindows("main");
    mockIPC((cmd, args) => {
      if (cmd !== "hylla_search") throw `the test's desktop has no ${cmd}`;
      sent.push((args as { query: { kind: string | null } }).query.kind);
      return { items: [], next_cursor: null, truncated: false };
    });
    const { rerender } = render(
      <SearchPane flowKinds={["code.function_item", "code.impl_item"]} />,
    );
    const settle = () =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
      });
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "x" },
      });
      fireEvent.change(screen.getByTestId("search-kind"), {
        target: { value: "code.impl_item" },
      });
    });
    await settle();
    expect(sent[sent.length - 1]).toBe("code.impl_item");
    rerender(<SearchPane flowKinds={["code.function_item"]} />);
    await settle();
    expect(sent[sent.length - 1]).toBeNull();
    const select = screen.getByTestId("search-kind") as HTMLSelectElement;
    expect(select.value).toBe("__any__");
  });

  it("shows its whole value on the phone: a short word in sight, the whole one read", () => {
    desktop({ hits: [] });
    render(
      <GraphLayoutProvider value={graphLayoutFor(375, 667)}>
        <SearchPane focusNode={() => true} />
      </GraphLayoutProvider>,
    );
    const any = screen
      .getByTestId("search-kind")
      .querySelector<HTMLOptionElement>('option[value="__any__"]');
    expect(any?.textContent).toBe("Any");
    expect(any?.getAttribute("aria-label")).toBe("Any kind");
    cleanup();
    render(
      <GraphLayoutProvider value={graphLayoutFor(514, 700)}>
        <SearchPane focusNode={() => true} />
      </GraphLayoutProvider>,
    );
    expect(
      screen.getByTestId("search-kind").querySelector('option[value="__any__"]')
        ?.textContent,
    ).toBe("Any kind");
  });
});
