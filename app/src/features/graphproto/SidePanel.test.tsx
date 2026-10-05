// @vitest-environment jsdom

import { toGraphology } from "@/features/graph/toGraphology";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Chain } from "./chain";
import { CHOICE_NOTE, type Choice } from "./choices";
import type { BoardNode } from "./compact";
import type { BoardData } from "./protoData";
import { SidePanel } from "./SidePanel";

afterEach(cleanup);

const node: BoardNode = {
  id: "f1",
  ident: "F1",
  title: "F1 · How a link crosses stores",
  section: null,
  question: "What is stored?",
  needs_you: true,
  answered: false,
  unblocks: [],
  in_short: null,
  options: [
    { label: "a", short: "", text: "A direct link.", rec: false, changes: [] },
    { label: "b", short: "", text: "An anchor.", rec: true, changes: ["f2"] },
  ],
};

const data: BoardData = {
  graph: toGraphology({
    nodes: [
      { id: "f1", name: "F1", kind: "k", has_children: false, enriched: false },
    ],
    edges: [],
    node_total: 1,
    edge_total: 0,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  }),
  source: "board.json",
  node: new Map([["f1", node]]),
  sections: new Map(),
  leftOut: [],
};

const chain: Chain = { focus: "f1", up: new Map(), down: new Map() };

function panel(over: Partial<Parameters<typeof SidePanel>[0]> = {}) {
  const props = {
    data,
    id: "f1",
    face: {
      title: "How a link crosses stores",
      tag: "F1",
      hue: null,
      flag: null,
    },
    kind: "Needs you",
    chain,
    faceOf: () => ({ title: "x", tag: null, hue: null, flag: null }),
    preview: null,
    onPreview: vi.fn(),
    previewCount: 0,
    choices: [] as Choice[],
    onChoose: vi.fn(),
    onGo: vi.fn(),
    onEscape: vi.fn(),
    onClose: vi.fn(),
    ...over,
  };
  render(<SidePanel {...props} />);
  return props;
}

describe("SidePanel", () => {
  it("hands Esc pressed on any control inside it to the stage", () => {
    const props = panel();
    const option = screen.getByRole("button", { name: /A direct link/ });
    option.focus();
    fireEvent.keyDown(option, { key: "Escape" });
    expect(props.onEscape).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(option, { key: "Enter" });
    expect(props.onEscape).toHaveBeenCalledTimes(1);
  });

  it("records the previewed option when Choose is pressed", () => {
    const props = panel({ preview: "b", previewCount: 1 });
    fireEvent.click(screen.getByRole("button", { name: "Choose b" }));
    expect(props.onChoose).toHaveBeenCalledWith("b");
  });

  it("says under a chosen option exactly where the choice is kept", () => {
    panel({
      choices: [{ node: "f1", option: "b", at: "2026-10-05T09:30:00.000Z" }],
    });
    const notes = screen.getAllByRole("status");
    expect(notes).toHaveLength(1);
    expect(notes[0].textContent).toContain(CHOICE_NOTE);
  });
});
