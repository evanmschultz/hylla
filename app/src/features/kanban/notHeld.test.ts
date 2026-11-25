import { describe, expect, it } from "vitest";
import { notHeldWords, withNotHeld } from "./notHeld";

// The core's notes a desktop write can get, as `hylla_work::NOT_HELD_NOTE`
// and `hylla_work::NOT_READ_NOTE` say them. A reply's asker not running is
// kept with NOT_HELD. A new card or a comment whose recipients the person
// picked is told only NOT_READ; one no one picked for can also be told
// `hylla_work::SKIPPED_NOTE`, which `KanbanPage.test.tsx` shows.
const NOT_HELD =
  "nobody holds this name now; it is kept for the next agent that takes it";
const NOT_READ =
  "Hylla could not check who holds these names now; the message is stored";

describe("what the core told about the names of a stored write", () => {
  it("says the names, then the core's note, when the core names them", () => {
    expect(notHeldWords({ names: ["valv"], note: NOT_HELD })).toBe(
      `valv: ${NOT_HELD}`,
    );
    // Several names are joined in words, whatever the note.
    expect(
      notHeldWords({ names: ["valv", "lagom", "orch"], note: NOT_HELD }),
    ).toBe(`valv, lagom and orch: ${NOT_HELD}`);
  });

  it("says the core's note alone when it could not check, and names no one", () => {
    expect(notHeldWords({ names: [], note: NOT_READ })).toBe(NOT_READ);
  });

  it("says nothing when the core told nothing", () => {
    expect(notHeldWords(undefined)).toBeNull();
    expect(withNotHeld("Comment saved.", undefined)).toBe("Comment saved.");
  });

  it("follows the screen's own words for the send", () => {
    expect(withNotHeld("Comment saved.", { names: [], note: NOT_READ })).toBe(
      `Comment saved. ${NOT_READ}`,
    );
    expect(
      withNotHeld("Reply saved.", { names: ["valv"], note: NOT_HELD }),
    ).toBe(`Reply saved. valv: ${NOT_HELD}`);
    expect(withNotHeld("Reply saved.", { names: [], note: NOT_READ })).toBe(
      `Reply saved. ${NOT_READ}`,
    );
  });
});
