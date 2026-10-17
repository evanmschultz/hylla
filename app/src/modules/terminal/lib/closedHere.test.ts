import {
  clearLinkInfos,
  clearLinkNotices,
  linkInfos,
  linkNotices,
} from "@/lib/remote/linkStatus";
import { afterEach, describe, expect, it } from "vitest";
import { closedWords, markClosedHere, sayTabGone } from "./closedHere";
import { goneWords } from "./keptTabs";

afterEach(() => {
  clearLinkNotices();
  clearLinkInfos();
});

// DL-660: a terminal this person closed is closed everywhere, and its tab
// here going is what they asked for. Only that close is said to be one, and
// as plain information; any other end stays the plain notice it was.
describe("a phone tab whose terminal went", () => {
  it("says one this person closed as closed, in an information line", () => {
    markClosedHere(4, 400);
    sayTabGone("gone:2", "workspace · zsh 1", 4, 400);
    expect([linkInfos(), linkNotices()]).toEqual([
      ["Closed “workspace · zsh 1”."],
      [],
    ]);
  });

  it("never says closed of one nobody here closed", () => {
    sayTabGone("gone:2", "workspace · zsh 1", 4, 400);
    expect([linkInfos(), linkNotices()]).toEqual([
      [],
      [goneWords("workspace · zsh 1")],
    ]);
  });

  // A number is handed out afresh each desktop launch: the shell decides.
  it("never says closed of another shell under the same number", () => {
    markClosedHere(4, 400);
    sayTabGone("gone:2", "a", 4, 999);
    sayTabGone("gone:3", "b", 4, 400);
    expect(linkInfos()).toEqual([closedWords("b")]);
    expect(linkNotices()).toEqual([goneWords("a")]);
  });

  it("says a close once: a later end under that number is not it", () => {
    markClosedHere(5, 500);
    sayTabGone("gone:2", "a", 5, 500);
    sayTabGone("gone:3", "a", 5, 500);
    expect(linkNotices()).toEqual([goneWords("a")]);
  });

  // A pane whose shell the phone opened knows its number, not its shell.
  it("matches by number alone where the tab does not know its shell", () => {
    markClosedHere(6, 600);
    sayTabGone("gone-leaf:9", "c", 6, undefined);
    expect(linkInfos()).toEqual(["Closed “c”."]);
  });
});
