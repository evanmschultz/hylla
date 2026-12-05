import { describe, expect, it } from "vitest";
import {
  BAR_BOX_CLASS,
  barBoxClass,
  barBoxId,
  boxState,
  DOCK_BOX_CLASS,
  DOCK_REM,
  dockBoxClass,
  FREE_MIN_REM,
  graphLayoutFor,
  graphState,
  SIDE_BOX_REM,
  WIDE_FROM_REM,
  WIDE_LAYOUT,
} from "./graphLayout";

describe("the graph lays itself out by its own container", () => {
  it("takes the narrow band in a pane beside other panes", () => {
    // The Mac app at 1280x800 opens the graph in a pane about 514 px wide.
    expect(graphLayoutFor(514, 700)).toEqual({
      band: "narrow",
      sheet: true,
      bar: true,
      barRows: 1,
      sideBoxPx: 320,
    });
  });

  it("keeps the bar at the Mac app's widest graph frame at 1280x800, 937 px", () => {
    // A docked column and the 320 px info box would leave the graph too
    // little: the wide band starts at 68rem (1088 px).
    expect(graphLayoutFor(937, 696)).toMatchObject({
      band: "narrow",
      bar: true,
      barRows: 1,
    });
  });

  it("takes the wide band on a full page, whatever the pane's window", () => {
    expect(graphLayoutFor(1280, 800).band).toBe("wide");
    expect(graphLayoutFor(1280, 800).sheet).toBe(false);
    expect(graphLayoutFor(1280, 800).bar).toBe(false);
    expect(graphLayoutFor(1280, 800).barRows).toBe(0);
  });

  it("takes the phone band on a phone's screen", () => {
    // The narrow band's bar, in two rows: nothing floats over the canvas.
    expect(graphLayoutFor(375, 667)).toMatchObject({
      band: "phone",
      sheet: true,
      bar: true,
      barRows: 2,
    });
    expect(graphLayoutFor(440, 956).band).toBe("phone");
  });

  it("starts the wide band where both columns leave a usable canvas between them", () => {
    // 68rem: the docked column (18rem), the least free canvas (30rem) and
    // the info box (20rem) side by side.
    expect(WIDE_FROM_REM).toBe(DOCK_REM + FREE_MIN_REM + SIDE_BOX_REM);
    expect(WIDE_FROM_REM).toBe(68);
    expect(graphLayoutFor(1088, 800).band).toBe("wide");
    expect(graphLayoutFor(1087, 800).band).toBe("narrow");
    // A tablet held upright and a docked pane are narrow.
    expect(graphLayoutFor(768, 1024).band).toBe("narrow");
    expect(graphLayoutFor(480, 700).band).toBe("narrow");
    expect(graphLayoutFor(479, 700).band).toBe("phone");
  });

  it("stays narrow in a wide container too low for the search row over a usable canvas", () => {
    expect(graphLayoutFor(1400, 511).band).toBe("narrow");
    expect(graphLayoutFor(1400, 512).band).toBe("wide");
  });

  it("follows the reader's text size: a larger rem narrows the band", () => {
    expect(graphLayoutFor(1280, 800, 20).band).toBe("narrow");
    expect(graphLayoutFor(1280, 800, 20).sideBoxPx).toBe(400);
    expect(graphLayoutFor(1280, 800, 0).band).toBe("wide");
  });

  it("is wide with no measured container", () => {
    expect(WIDE_LAYOUT.band).toBe("wide");
  });
});

describe("a box opened from the bar", () => {
  it("is shown only while it is the open one", () => {
    expect(barBoxClass("legend", "legend")).toBe(BAR_BOX_CLASS);
    expect(barBoxClass("legend", "status").split(" ")).toContain("hidden");
    expect(barBoxClass("legend", null).split(" ")).toContain("hidden");
  });

  it("keeps the artifact picker's own id, which its button names", () => {
    expect(barBoxId("artifacts")).toBe("artifact-pane");
    expect(barBoxId("ingest")).toBe("graph-box-ingest");
  });

  it("is never taller than the graph and never a hard pixel", () => {
    expect(BAR_BOX_CLASS).toMatch(/max-h-\[calc\(100%-1rem\)\]/);
    expect(BAR_BOX_CLASS).toMatch(/overflow-y-auto/);
    expect(BAR_BOX_CLASS).not.toMatch(/\d+px/);
  });

  it("is a card in the docked column, left out only while it has nothing to show", () => {
    expect(DOCK_BOX_CLASS).not.toMatch(/absolute|fixed|\d+px/);
    expect(dockBoxClass("absent").split(" ")).toContain("hidden");
    expect(dockBoxClass("rebuilding")).toBe(DOCK_BOX_CLASS);
    expect(dockBoxClass("filled")).toBe(DOCK_BOX_CLASS);
  });

  it("is never hidden by being empty: what it shows decides", () => {
    // An empty box hidden by CSS left its button saying it was open.
    expect(BAR_BOX_CLASS).not.toMatch(/:empty/);
    expect(DOCK_BOX_CLASS).not.toMatch(/:empty/);
  });
});

describe("what the graph gives the boxes it fills", () => {
  it("follows the graph and the canvas on the map, and is absent in Flow, where no canvas fills them", () => {
    const cases = [
      {
        name: "map, no graph",
        present: false,
        canvasIn: false,
        flow: false,
        want: "absent",
      },
      {
        name: "map, canvas out for a rebuild",
        present: true,
        canvasIn: false,
        flow: false,
        want: "rebuilding",
      },
      {
        name: "map, canvas in",
        present: true,
        canvasIn: true,
        flow: false,
        want: "filled",
      },
      {
        name: "Flow, no graph",
        present: false,
        canvasIn: false,
        flow: true,
        want: "absent",
      },
      {
        name: "Flow, a graph and no canvas",
        present: true,
        canvasIn: false,
        flow: true,
        want: "absent",
      },
    ] as const;
    for (const c of cases) {
      expect(graphState(c.present, c.canvasIn, c.flow), c.name).toBe(c.want);
    }
  });

  it("leaves the picker and the ingest form filled in Flow; the boxes the canvas fills are absent", () => {
    const flow = graphState(true, false, true);
    const cases = [
      { box: "artifacts", want: "filled" },
      { box: "ingest", want: "filled" },
      { box: "concepts", want: "absent" },
      { box: "status", want: "absent" },
      { box: "legend", want: "absent" },
    ] as const;
    for (const c of cases) {
      expect(boxState(c.box, flow), c.box).toBe(c.want);
    }
  });
});
