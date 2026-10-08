// @vitest-environment jsdom

import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mockPhoneShell, stubBrowserGaps } from "./phoneShell.test-support";
// Transforms the graph the bootstrap mounts while collecting, where no test
// timeout runs; cold, under load, it costs seconds inside the spec.
import "./MobileApp";
import "./MobileShell";
import "./QuestionLinks";

describe("the phone's bootstrap", () => {
  afterEach(() => {
    document.getSelection()?.removeAllRanges();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
  });

  it("guards a selection handle's drag against a panel's scroll lock", async () => {
    // The whole bootstrap mounts: an unpaired phone, which draws its pairing
    // screen, with no link waiting to be opened.
    vi.stubEnv("MODE", "mobile");
    stubBrowserGaps();
    mockPhoneShell({
      link: new FakeNativeLink(),
      answer: (cmd) => (cmd === "question_link_take" ? null : undefined),
      platformAnswersNull: true,
      events: true,
    });
    document.body.innerHTML =
      '<div id="mobile-root"></div><h4>Which name should the release use?</h4>';
    const text = document.querySelector("h4") as HTMLElement;
    // A scroll lock as react-remove-scroll binds it: on the document, cancelling.
    const cancel = (e: Event) => e.preventDefault();
    document.addEventListener("touchmove", cancel, { passive: false });
    const moveCancelled = () => {
      const move = new Event("touchmove", { bubbles: true, cancelable: true });
      text.dispatchEvent(move);
      return move.defaultPrevented;
    };
    const range = document.createRange();
    range.selectNodeContents(text);
    document.getSelection()?.addRange(range);
    const before = moveCancelled();

    await import("./main");

    const after = moveCancelled();
    document.removeEventListener("touchmove", cancel);
    expect([before, after]).toEqual([true, false]);
    // Control: the bootstrap really mounted the phone's app, not nothing.
    await vi.waitFor(() =>
      expect(document.getElementById("mobile-root")?.textContent).toContain(
        "Pair with your computer",
      ),
    );
  }, 30_000);
});
