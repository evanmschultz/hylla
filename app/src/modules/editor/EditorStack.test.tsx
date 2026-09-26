// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const panes = vi.hoisted(() => new Map<string, boolean | undefined>());

vi.mock("./EditorPane", async () => {
  const { forwardRef } = await import("react");
  return {
    EditorPane: forwardRef(function EditorPane(props: {
      path: string;
      active?: boolean;
    }) {
      panes.set(props.path, props.active);
      return null;
    }),
  };
});
vi.mock("@/modules/markdown", () => ({ MarkdownViewToggle: () => null }));

import type { Tab } from "@/modules/tabs";
import { EditorStack } from "./EditorStack";

afterEach(() => {
  cleanup();
  panes.clear();
});

function tab(id: number, path: string) {
  return { id, kind: "editor", title: path, path, dirty: true, preview: false };
}

function stack(activeId: number) {
  const tabs = [tab(1, "/a.ts"), tab(2, "/b.ts")] as unknown as Tab[];
  return (
    <EditorStack
      tabs={tabs}
      activeId={activeId}
      onDirtyChange={() => {}}
      registerHandle={() => {}}
      onCloseTab={() => {}}
      onSetMarkdownView={() => {}}
    />
  );
}

describe("editor stack", () => {
  it("only the visible tab's editor is active, so leaving a tab can save it", () => {
    const view = render(stack(1));
    expect(Object.fromEntries(panes)).toEqual({
      "/a.ts": true,
      "/b.ts": false,
    });
    view.rerender(stack(2));
    expect(Object.fromEntries(panes)).toEqual({
      "/a.ts": false,
      "/b.ts": true,
    });
  });
});
