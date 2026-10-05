// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import { focusWhenShown } from "./FeatureSurface";

/** A view on screen: jsdom lays nothing out, so it says it has a box. */
function shownView(): { view: HTMLElement; box: HTMLTextAreaElement } {
  const view = document.createElement("section");
  view.tabIndex = -1;
  view.getClientRects = () =>
    [{}] as unknown as ReturnType<HTMLElement["getClientRects"]>;
  const box = document.createElement("textarea");
  view.append(box);
  document.body.append(view);
  return { view, box };
}

afterEach(() => {
  document.body.replaceChildren();
});

describe("focusWhenShown", () => {
  it("lands on the view when focus is elsewhere", () => {
    const { view } = shownView();
    const outside = document.createElement("button");
    document.body.append(outside);
    outside.focus();
    focusWhenShown(view)();
    expect(document.activeElement).toBe(view);
  });

  it("leaves focus the view already put inside it, as a question's answer box", () => {
    const { view, box } = shownView();
    box.focus();
    focusWhenShown(view)();
    expect(document.activeElement).toBe(box);
  });
});
