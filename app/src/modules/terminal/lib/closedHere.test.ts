import {
  clearLinkInfos,
  clearLinkNotices,
  linkInfos,
  linkNotices,
} from "@/lib/remote/linkStatus";
import { afterEach, describe, expect, it } from "vitest";
import { closedWords, markClosedHere, sayTabGone } from "./closedHere";
import { goneWords } from "./keptTabs";

/** Two computers' own ids, as their terminal lists carry them. */
const MAC = "3f1c9a52-7d10-4c1e-9a7b-0d5e2f6a8b41";
const OTHER = "b2e4d6f8-1a3c-4e5f-8a9b-c0d1e2f3a4b5";

afterEach(() => {
  clearLinkNotices();
  clearLinkInfos();
});

// DL-660: a terminal this person closed is closed everywhere, and its tab
// here going is what they asked for. Only that close is said to be one, and
// as plain information; any other end stays the plain notice it was.
describe("a phone tab whose terminal went", () => {
  it("says one this person closed as closed, in an information line", () => {
    markClosedHere(MAC, 4, 400);
    sayTabGone("gone:2", "workspace · zsh 1", 4, MAC, 2);
    expect([linkInfos(), linkNotices()]).toEqual([
      ["Closed “workspace · zsh 1”."],
      [],
    ]);
  });

  it("never says closed of one nobody here closed", () => {
    sayTabGone("gone:2", "workspace · zsh 1", 4, MAC, 2);
    expect([linkInfos(), linkNotices()]).toEqual([
      [],
      [goneWords("workspace · zsh 1")],
    ]);
  });

  // A terminal's number is never handed out again on its computer, so it
  // names the terminal there: the shell pid a tab saved and the one the list
  // read can differ (a tab opened on the phone, a shell adopted after a
  // relaunch), and a person's close must never read as a loss (proof 5, p42).
  it("says closed by number even where the tab saved another shell pid", () => {
    markClosedHere(MAC, 4, 400);
    sayTabGone("gone:2", "a", 4, MAC, 2);
    expect([linkInfos(), linkNotices()]).toEqual([[closedWords("a")], []]);
  });

  it("says a close once: a later end under that number is not it", () => {
    markClosedHere(MAC, 5, 500);
    sayTabGone("gone:2", "a", 5, MAC, 2);
    sayTabGone("gone:3", "a", 5, MAC, 3);
    expect(linkNotices()).toEqual([goneWords("a")]);
  });

  // A pane whose shell the phone opened knows its number, not its shell.
  it("matches by number alone where the tab does not know its shell", () => {
    markClosedHere(MAC, 6, 600);
    sayTabGone("gone-leaf:9", "c", 6, MAC, 2);
    expect(linkInfos()).toEqual(["Closed “c”."]);
  });

  // Numbers repeat across computers: a phone paired again with another one
  // meets the same numbers there. A close on one computer is never said of
  // the other's terminal, and is still said of its own.
  it("never says a close on one computer of another computer's terminal under its number", () => {
    markClosedHere(MAC, 8, 800);
    sayTabGone("gone:2", "other", 8, OTHER, 2);
    sayTabGone("gone:3", "mine", 8, MAC, 3);
    expect([linkInfos(), linkNotices()]).toEqual([
      [closedWords("mine")],
      [goneWords("other")],
    ]);
  });

  // A list that has not said which computer it is cannot match a close.
  it("says gone, never closed, where the computer is not known", () => {
    markClosedHere(MAC, 9, 900);
    sayTabGone("gone:2", "d", 9, null, 2);
    expect([linkInfos(), linkNotices()]).toEqual([[], [goneWords("d")]]);
  });
});
