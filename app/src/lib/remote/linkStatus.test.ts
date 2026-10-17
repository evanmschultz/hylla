import { afterEach, describe, expect, it } from "vitest";
import {
  clearLinkInfos,
  clearLinkNotices,
  endPairing,
  linkInfos,
  linkNotices,
  sayLinkInfo,
  sayLinkNotice,
} from "./linkStatus";

const GONE = "“Terminal 1” is no longer on your computer.";

afterEach(() => {
  clearLinkNotices();
  clearLinkInfos();
});

// What a person did themselves is no fault: it is said apart from what went
// wrong, so one Dismiss never takes down an error with it, nor an error
// colour fall on a plain report.
describe("link infos", () => {
  it("are kept apart from the notices of what went wrong", () => {
    const closed = "Closed “workspace · zsh 1”.";
    sayLinkInfo("closed:4", closed);
    sayLinkNotice("nothing-started", "No terminal started.");
    expect([linkInfos(), linkNotices()]).toEqual([
      [closed],
      ["No terminal started."],
    ]);

    clearLinkNotices();
    expect([linkInfos(), linkNotices()]).toEqual([[closed], []]);
    sayLinkNotice("nothing-started", "No terminal started.");
    clearLinkInfos();
    expect([linkInfos(), linkNotices()]).toEqual([
      [],
      ["No terminal started."],
    ]);
  });

  it("go when the pairing ends, as the notices do", () => {
    sayLinkInfo("closed:4", "Closed “workspace · zsh 1”.");
    endPairing();
    expect(linkInfos()).toEqual([]);
  });
});

describe("link notices", () => {
  // The phone learns a mirrored terminal is gone twice over — from the
  // desktop's listing and from a keystroke the desktop refused — and each
  // says it under its own source. The reader lost one terminal.
  it("shows the same words once, whichever sources said them", () => {
    sayLinkNotice("gone:4", GONE);
    sayLinkNotice("gone-leaf:9", GONE);
    expect(linkNotices()).toEqual([GONE]);
  });

  it("still shows different words from different sources", () => {
    const other = "“Terminal 2” is no longer on your computer.";
    sayLinkNotice("gone:4", GONE);
    sayLinkNotice("gone:5", other);
    expect(linkNotices()).toEqual([GONE, other]);
  });

  it("a source's later line replaces its earlier one", () => {
    sayLinkNotice("pty:7", "first");
    sayLinkNotice("pty:7", "second");
    expect(linkNotices()).toEqual(["second"]);
  });
});
