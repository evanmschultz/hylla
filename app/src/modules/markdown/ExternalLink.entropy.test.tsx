// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MarkdownText } from "./MarkdownText";

const openUrl = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl }));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

/** Card text as an untrusted item shows it, settled. */
async function card(text: string) {
  const view = render(<MarkdownText untrusted text={`${text}\n\nThe end.`} />);
  await screen.findByText("The end.");
  return view;
}

describe("external links under hostile or odd card text", () => {
  it.each([
    "[x](HTTPS://EXAMPLE.COM/A)",
    "[x](MAILTO:someone@example.com)",
    "[x](data:text/html,<script>alert(1)</script>)",
    "[x](vbscript:msgbox(1))",
    "[x](&#106;avascript:alert(1))",
    "[x](java\tscript:alert(1))",
    "[x](//evil.example/path)",
    '<a href="javascript:alert(1)">x</a>',
  ])("%s gives nothing to press, run or open", async (text) => {
    const open = vi.fn();
    vi.stubGlobal("open", open);
    const { container } = await card(text);
    expect(container.querySelector("button, a, script")).toBeNull();
    fireEvent.click(screen.getByText(/x/), { metaKey: true });
    expect(openUrl).not.toHaveBeenCalled();
    expect(open).not.toHaveBeenCalled();
  });

  it("a raw link's event handler is dropped; its URL still asks first", async () => {
    const { container } = await card(
      '<a href="https://example.com" onclick="alert(1)">raw</a>',
    );
    expect(container.querySelector("[onclick]")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "raw" }));
    expect(
      screen.getByRole("dialog", { name: "Open external link?" }),
    ).toBeTruthy();
    expect(openUrl).not.toHaveBeenCalled();
  });

  it("a look-alike host is shown as the host it really opens", async () => {
    await card("[apple](https://аpple.com/)");
    fireEvent.click(screen.getByRole("button", { name: "apple" }));
    expect(screen.getByRole("dialog").textContent).toContain(
      "https://xn--pple-43d.com/",
    );
  });

  it("a very long URL is one button that opens exactly that URL", async () => {
    openUrl.mockResolvedValue(undefined);
    const long = `https://example.com/${"a".repeat(20000)}`;
    const { container } = await card(`[long](${long})`);
    expect(container.querySelectorAll("button")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "long" }), {
      metaKey: true,
    });
    expect(openUrl).toHaveBeenCalledExactlyOnceWith(long);
  });

  it("many links in one card each open their own URL", async () => {
    openUrl.mockResolvedValue(undefined);
    const text = Array.from(
      { length: 300 },
      (_, i) => `[l${i}](https://example.com/${i})`,
    ).join(" ");
    const { container } = await card(text);
    expect(container.querySelectorAll("button")).toHaveLength(300);
    fireEvent.click(screen.getByRole("button", { name: "l299" }), {
      metaKey: true,
    });
    expect(openUrl).toHaveBeenCalledExactlyOnceWith("https://example.com/299");
  });
});
