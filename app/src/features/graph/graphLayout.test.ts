import { describe, expect, it } from "vitest";
import {
  BAR_BOX_CLASS,
  barBoxClass,
  barBoxId,
  graphLayoutFor,
  WIDE_LAYOUT,
} from "./graphLayout";

describe("the graph lays itself out by its own container", () => {
  it("takes the narrow band in a pane beside other panes", () => {
    // The Mac app at 1280x800 opens the graph in a pane about 514 px wide.
    expect(graphLayoutFor(514, 700)).toEqual({
      band: "narrow",
      sheet: true,
      bar: true,
      sideBoxPx: 320,
    });
  });

  it("takes the wide band on a full page, whatever the pane's window", () => {
    expect(graphLayoutFor(1280, 800).band).toBe("wide");
    expect(graphLayoutFor(1280, 800).sheet).toBe(false);
    expect(graphLayoutFor(1280, 800).bar).toBe(false);
  });

  it("takes the phone band on a phone's screen", () => {
    expect(graphLayoutFor(375, 667)).toMatchObject({
      band: "phone",
      sheet: true,
      bar: false,
    });
    expect(graphLayoutFor(440, 956).band).toBe("phone");
  });

  it("starts the wide band where no box covers another", () => {
    // 68rem: the picker (17rem), the search box (28rem, centred) and the
    // info box (20rem) side by side.
    expect(graphLayoutFor(1088, 800).band).toBe("wide");
    expect(graphLayoutFor(1087, 800).band).toBe("narrow");
    // A tablet held upright and a docked pane are narrow.
    expect(graphLayoutFor(768, 1024).band).toBe("narrow");
    expect(graphLayoutFor(480, 700).band).toBe("narrow");
    expect(graphLayoutFor(479, 700).band).toBe("phone");
  });

  it("stays narrow in a wide container too short for the left column", () => {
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
});
