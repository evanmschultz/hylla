// @vitest-environment jsdom

import { roleOf } from "@/styles/textRole.test-support";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { SidebarFeature } from "./SidebarFeature";
import { ViewFrame } from "./ViewFrame";

afterEach(cleanup);

const none = () => {};

// DL-598 item 2: a panel's title is the same kind of header wherever it is,
// so it draws at the one panel role. The board's own heading is held in
// `KanbanPage.test.tsx`, the terminals list's in `TerminalsPanel.test.tsx`,
// the file list's in `FileExplorer.drill.test.tsx`.
describe("a panel's title", () => {
  it("the graph's bar names its view at the panel role", () => {
    render(
      <ViewFrame label="Graph" actions={null}>
        <p>canvas</p>
      </ViewFrame>,
    );
    const title = screen.getByText("Graph");
    expect([roleOf(title), title.hasAttribute("data-panel-title")]).toEqual([
      "panel",
      true,
    ]);
  });

  it.each([
    ["open in the main area", true, "kanban"],
    ["needing more room", false, "graph"],
  ] as const)("a view %s keeps its title in the sidebar at the panel role", (_why, inMain, kind) => {
    render(
      <SidebarFeature
        kind={kind}
        viewId={kind}
        label="Graph"
        inMain={inMain}
        focusKey={null}
        onExpand={none}
        onGoTo={none}
        onMoveHere={none}
      />,
    );
    const title = screen.getByRole("heading", { name: "Graph" });
    expect([roleOf(title), title.hasAttribute("data-panel-title")]).toEqual([
      "panel",
      true,
    ]);
  });
});
