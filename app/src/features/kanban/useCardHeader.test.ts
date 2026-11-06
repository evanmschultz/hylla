// @vitest-environment jsdom

import { afterEach, expect, it } from "vitest";
import { typedLineOutOfRoom } from "./useCardHeader";

afterEach(() => document.body.replaceChildren());

it("does not fold a feasible typed line because a held row has not scrolled to its stop", () => {
  const panel = document.createElement("div");
  panel.innerHTML = `<div data-card-dock><form data-composer><div data-composer-held></div><textarea style="line-height: 20px; padding-bottom: 8px"></textarea><div data-composer-send-row><button type="submit">Send</button></div></form></div>`;
  document.body.append(panel);
  const dock = panel.querySelector<HTMLElement>("[data-card-dock]")!;
  const held = panel.querySelector<HTMLElement>("[data-composer-held]")!;
  const box = panel.querySelector("textarea")!;
  const send = panel.querySelector("button")!;
  let scroll = 0;
  let height = 221;
  const rect = (top: number, bottom: number) =>
    ({
      top,
      bottom,
      height: bottom - top,
      left: 0,
      right: 300,
      width: 300,
      x: 0,
      y: top,
      toJSON: () => ({}),
    }) as DOMRect;
  dock.getBoundingClientRect = () => rect(100, 100 + height);
  Object.defineProperty(dock, "clientHeight", { get: () => height });
  Object.defineProperty(held, "offsetHeight", { value: 40 });
  held.getBoundingClientRect = () =>
    rect(Math.max(100, 210 - scroll), Math.max(140, 250 - scroll));
  box.getBoundingClientRect = () => rect(240 - scroll, 328 - scroll);
  send.getBoundingClientRect = () => rect(340 - scroll, 380 - scroll);
  box.focus();

  // The line-to-Send span is 80px; the held row needs only 40px at its stop.
  expect(typedLineOutOfRoom(panel)).toBe(false);
  scroll = 90;
  expect(typedLineOutOfRoom(panel)).toBe(false);
  height = 100;
  expect(typedLineOutOfRoom(panel)).toBe(true);
});
