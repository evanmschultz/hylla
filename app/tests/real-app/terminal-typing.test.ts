// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { terminalTypingSurface } from "./terminal-typing";

afterEach(() => {
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function fixture() {
  document.body.innerHTML = `<button data-tab-activation aria-pressed="true" title="Terminal 42"></button>
    <section><div data-pane-leaf="42"><div class="xterm"><textarea class="xterm-helper-textarea"></textarea></div></div>
    <div data-ai-input-bar><div class="cm-content" contenteditable="false"></div></div></section>`;
  // jsdom has no layout; preserve the hidden-but-laid-out condition explicitly.
  vi.spyOn(Element.prototype, "getClientRects").mockReturnValue([
    {},
  ] as unknown as DOMRectList);
  return {
    grid: document.querySelector<HTMLTextAreaElement>("textarea")!,
    prompt: document.querySelector<HTMLElement>(".cm-content")!,
    pane: document.querySelector<HTMLElement>("[data-pane-leaf]")!,
  };
}

it("rejects a hidden but laid-out grid, then accepts it when shown", () => {
  const { grid, pane } = fixture();
  pane.style.visibility = "hidden";
  expect(grid.getClientRects()).toHaveLength(1);
  expect(terminalTypingSurface(42)).toBeNull();
  pane.style.visibility = "visible";
  expect(terminalTypingSurface(42)).toBe(grid);
});

it("rejects a disabled grid and prefers the editable prompt", () => {
  const { grid, prompt } = fixture();
  grid.disabled = true;
  expect(terminalTypingSurface(42)).toBeNull();
  prompt.setAttribute("contenteditable", "true");
  expect(terminalTypingSurface(42)).toBe(prompt);
  grid.disabled = false;
  expect(terminalTypingSurface(42)).toBe(prompt);
});

it("rejects the wrong active terminal and does not use an outside editor", () => {
  fixture();
  expect(terminalTypingSurface(7)).toBeNull();
  document.querySelector("textarea")!.remove();
  const outside = document.createElement("div");
  outside.setAttribute("contenteditable", "true");
  document.body.append(outside);
  expect(terminalTypingSurface(42)).toBeNull();
});
