import { afterEach, describe, expect, it } from "vitest";
import {
  clearLinkInfos,
  clearLinkNotices,
  endPairing,
  linkInfos,
  linkNotices,
  personMoved,
  sayLinkInfo,
  sayLinkNotice,
  sayTerminalInfo,
  sayTerminalNotice,
  setLinkStatus,
  setTerminalOnScreen,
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

// DL-685 item 5: a notice about one terminal never stays over another. It
// names its terminal, and it goes when the person moves to another one.
describe("notices about one terminal", () => {
  afterEach(() => setTerminalOnScreen(null));

  it("go when the person moves to another terminal; others stay", () => {
    setTerminalOnScreen(1);
    sayTerminalNotice("pty:7", "Typing in “zsh 7” was not sent.", 1);
    sayLinkNotice("nothing-started", "No terminal started.");
    setTerminalOnScreen(1);
    expect(linkNotices()).toEqual([
      "Typing in “zsh 7” was not sent.",
      "No terminal started.",
    ]);
    setTerminalOnScreen(2);
    expect(linkNotices()).toEqual(["No terminal started."]);
  });

  // DL-686 item 2: the tab on screen closes. One line names it, sits over the
  // tab the person lands on, and names that tab too; the screen that follows
  // is not the person moving, so the line stays until they do move.
  it("about a tab closing on screen, names it and the tab landed on, until the person moves", () => {
    setTerminalOnScreen(3, "zsh 10");
    sayTerminalInfo("gone:3", "Closed “zsh 10”.", 3, true);
    setTerminalOnScreen(4, "zsh 4");
    expect(linkInfos()).toEqual(["Closed “zsh 10”. Now on “zsh 4”."]);
    setTerminalOnScreen(5, "zsh 5");
    expect(linkInfos()).toEqual([]);
  });

  // DL-686 item 2: the close line goes when the person next moves — a tap or
  // a keystroke, as well as another terminal. The screen that follows the
  // close is not the person moving, so a line still on its way stays.
  it("about a closed tab, goes at the person's next tap or keystroke, and only once it has landed", () => {
    setTerminalOnScreen(3, "zsh 10");
    sayTerminalInfo("gone:3", "Closed “zsh 10”.", 3, true);
    personMoved();
    const before = linkInfos();
    setTerminalOnScreen(4, "zsh 4");
    const landed = linkInfos();
    // Not a close line: a tap is no reason for it to go.
    sayTerminalNotice("pty:4", "Typing in “zsh 4” was not sent.", null);
    personMoved();
    expect([before, landed, linkInfos(), linkNotices()]).toEqual([
      ["Closed “zsh 10”."],
      ["Closed “zsh 10”. Now on “zsh 4”."],
      [],
      ["Typing in “zsh 4” was not sent."],
    ]);
  });

  // The tab landed on is named only once the computer says its name: until
  // then the screen shows no name, and the line names none either. When the
  // name comes, the line says it, as the screen does.
  it("about a closed tab, names the tab landed on once its name is known", () => {
    setTerminalOnScreen(3, "zsh 10");
    sayTerminalInfo("gone:3", "Closed “zsh 10”.", 3, true);
    setTerminalOnScreen(4, null);
    const unnamed = linkInfos();
    setTerminalOnScreen(4, "zsh 4");
    expect([unnamed, linkInfos()]).toEqual([
      ["Closed “zsh 10”."],
      ["Closed “zsh 10”. Now on “zsh 4”."],
    ]);
  });

  // A quit or a relaunch of the computer: the terminal it named is no longer
  // on any screen, and a fresh one opens under it.
  it("about a closed tab, goes when the computer goes away", () => {
    setLinkStatus("live");
    setTerminalOnScreen(3, "zsh 10");
    sayTerminalNotice("gone:3", GONE, 3, true);
    setTerminalOnScreen(4, "zsh 4");
    const landed = linkNotices();
    setLinkStatus("lost");
    expect([landed, linkNotices()]).toEqual([[`${GONE} Now on “zsh 4”.`], []]);
    setLinkStatus("connecting");
  });

  // DL-686 item 2, the v18 case: the computer closes a terminal the phone
  // does not show. Its line never shows over the one on screen, nor later.
  it("about a tab out of sight, never shows over the one on screen", () => {
    setTerminalOnScreen(4, "zsh 4");
    sayTerminalInfo("gone:2", "Closed “zsh 2”.", 2, true);
    sayTerminalNotice("gone:8", GONE, 8, true);
    expect([linkInfos(), linkNotices()]).toEqual([[], []]);
    setTerminalOnScreen(5, "zsh 5");
    expect([linkInfos(), linkNotices()]).toEqual([[], []]);
  });
});
