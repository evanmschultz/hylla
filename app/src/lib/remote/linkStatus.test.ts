import { afterEach, describe, expect, it } from "vitest";
import { clearLinkNotices, linkNotices, sayLinkNotice } from "./linkStatus";

const GONE = "Closed “Terminal 1”: the computer no longer has that terminal.";

afterEach(() => clearLinkNotices());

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
    const other =
      "Closed “Terminal 2”: the computer no longer has that terminal.";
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
