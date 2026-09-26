import { describe, expect, it } from "vitest";
import {
  checkReplayRing,
  formatBytes,
  InvalidReplayRing,
  REPLAY_RING_DEFAULT,
  REPLAY_RING_MIN,
  readReplayRing,
} from "./replayRing";

describe("the terminal's replay ring setting", () => {
  it("ships a size, and a stored one runs instead", () => {
    expect(readReplayRing(undefined)).toEqual({
      bytes: REPLAY_RING_DEFAULT,
      fault: null,
    });
    expect(readReplayRing(REPLAY_RING_MIN)).toEqual({
      bytes: REPLAY_RING_MIN,
      fault: null,
    });
  });

  it("reports a stored size no terminal can open with, naming its key", () => {
    for (const bad of [0, -1, 1.5, REPLAY_RING_MIN - 1, "1MB", null]) {
      const read = readReplayRing(bad);
      expect(read.bytes).toBe(REPLAY_RING_DEFAULT);
      expect(read.fault).toContain("terminal.replay_ring_bytes");
    }
  });

  it("refuses to store a size the desktop would refuse", () => {
    expect(() => checkReplayRing(0)).toThrow(InvalidReplayRing);
    expect(checkReplayRing(262_144)).toBe(262_144);
  });

  it("refuses a size below one read, naming the minimum", () => {
    // Smaller than a chunk, the ring can end up empty yet report trimmed output.
    expect(() => checkReplayRing(REPLAY_RING_MIN - 1)).toThrow(
      `at least ${REPLAY_RING_MIN}`,
    );
    expect(checkReplayRing(REPLAY_RING_MIN)).toBe(REPLAY_RING_MIN);
  });

  it("names sizes the way a person reads them", () => {
    expect([262_144, 1_048_576, 1000].map(formatBytes)).toEqual([
      "256 KB",
      "1 MB",
      "1,000 bytes",
    ]);
  });
});
