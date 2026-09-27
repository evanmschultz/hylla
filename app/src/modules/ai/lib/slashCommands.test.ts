import { describe, expect, it } from "vitest";
import { COMMAND_MARKER_RE, wrapWithCommandMarker } from "./slashCommands";

describe("the command marker", () => {
  it("round-trips a marker this build writes", () => {
    const text = wrapWithCommandMarker("do it", "plan");
    expect(text.startsWith("<hylla-command ")).toBe(true);
    expect(text.match(COMMAND_MARKER_RE)?.[1]).toBe("plan");
  });

  // Saved sessions hold the forked app's tag; losing it would show the raw
  // marker in every old chat.
  it("still reads the tag an older build saved", () => {
    const saved = '<terax-command name="plan" />\n\ndo it';
    const match = saved.match(COMMAND_MARKER_RE);
    expect(match?.[1]).toBe("plan");
    expect(saved.slice(match?.[0].length ?? 0)).toBe("do it");
  });
});
