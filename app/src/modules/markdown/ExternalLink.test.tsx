// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { ExternalLink } from "./ExternalLink";

const openUrl = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl }));
const native = vi.hoisted(() => ({ shell: true }));
vi.mock("@/lib/hylla/transport", () => ({
  isTauriRuntime: () => native.shell,
}));
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
  native.shell = true;
});

describe("external Markdown link", () => {
  it("asks in a named dialog, focuses Cancel, and returns focus without opening", async () => {
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    const trigger = screen.getByRole("button", { name: "example" });
    trigger.focus();
    fireEvent.click(trigger);
    const dialog = screen.getByRole("dialog", { name: "Open external link?" });
    expect(dialog.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Cancel" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(openUrl).not.toHaveBeenCalled();
  });
  it("opens the confirmed URL through the local native opener", async () => {
    openUrl.mockResolvedValue(undefined);
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    expect(openUrl).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Open link" }));
    await waitFor(() =>
      expect(openUrl).toHaveBeenCalledExactlyOnceWith("https://example.com"),
    );
  });
  it("Escape cancels without leaving the app", async () => {
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    const trigger = screen.getByRole("button", { name: "example" });
    trigger.focus();
    fireEvent.click(trigger);
    fireEvent.keyDown(screen.getByRole("button", { name: "Cancel" }), {
      key: "Escape",
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(trigger);
    expect(openUrl).not.toHaveBeenCalled();
  });
  it("Cmd-click opens directly without a confirmation", async () => {
    openUrl.mockResolvedValue(undefined);
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }), {
      metaKey: true,
    });
    await waitFor(() =>
      expect(openUrl).toHaveBeenCalledExactlyOnceWith("https://example.com"),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it.each([
    "/ref/r1",
    "#top",
    "streamdown:incomplete-link",
    "file:///etc/passwd",
    "javascript:alert(1)",
    "ftp://example.com/x",
    "hylla://open",
  ])("a link the opener may not open, %s, is its words only", (href) => {
    const { container } = render(
      <ExternalLink href={href}>words</ExternalLink>,
    );
    expect(screen.getByText("words")).toBeTruthy();
    expect(container.querySelector("a, button, [tabindex]")).toBeNull();
    fireEvent.click(screen.getByText("words"), { metaKey: true });
    expect(openUrl).not.toHaveBeenCalled();
  });
  it.each([
    "https://example.com/a?b=c",
    "http://example.com",
    "mailto:someone@example.com",
    "tel:+4612345",
  ])("Cmd-click hands %s to the opener", async (href) => {
    openUrl.mockResolvedValue(undefined);
    render(<ExternalLink href={href}>go</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "go" }), {
      metaKey: true,
    });
    await waitFor(() => expect(openUrl).toHaveBeenCalledExactlyOnceWith(href));
  });
  it("a chat message's web link asks, then opens through the local native opener", async () => {
    openUrl.mockResolvedValue(undefined);
    const open = vi.fn();
    vi.stubGlobal("open", open);
    const { MessageResponse } = await import(
      "@/components/ai-elements/message"
    );
    render(
      <MessageResponse>
        {"See [the docs](https://example.com/d)."}
      </MessageResponse>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "the docs" }));
    fireEvent.click(
      within(
        screen.getByRole("dialog", { name: "Open external link?" }),
      ).getByRole("button", { name: "Open link" }),
    );
    await waitFor(() =>
      expect(openUrl).toHaveBeenCalledExactlyOnceWith("https://example.com/d"),
    );
    expect(open).not.toHaveBeenCalled();
  });
  it("shows native failures and keeps the confirmation available to retry", async () => {
    openUrl.mockRejectedValue(new Error("opener unavailable"));
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    fireEvent.click(screen.getByRole("button", { name: "Open link" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "opener unavailable",
    );
    expect(screen.getByRole("dialog")).toBeTruthy();
    // A retry is possible: the button is live again once the attempt ends.
    expect(
      (screen.getByRole("button", { name: "Open link" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  });
  it("Open link cannot be pressed twice while the first open is under way", async () => {
    let finish: () => void = () => {};
    openUrl.mockReturnValue(
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
    );
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    const go = screen.getByRole("button", {
      name: "Open link",
    }) as HTMLButtonElement;
    fireEvent.click(go);
    await waitFor(() => expect(go.disabled).toBe(true));
    fireEvent.click(go);
    finish();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(openUrl).toHaveBeenCalledOnce();
  });
  it("asked again after a failure, the old error is gone", async () => {
    openUrl.mockRejectedValue(new Error("opener unavailable"));
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    const trigger = screen.getByRole("button", { name: "example" });
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("button", { name: "Open link" }));
    await screen.findByRole("alert");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(trigger);
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
  it.each([
    ["https://example.com/a", "This link opens in your default browser."],
    ["http://example.com", "This link opens in your default browser."],
    [
      "mailto:someone@example.com",
      "This link opens a new email in your mail app.",
    ],
    ["tel:+4612345", "This link opens Phone or FaceTime to call this number."],
  ])("the dialog says what opening %s does", (href, says) => {
    render(<ExternalLink href={href}>go</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "go" }));
    const dialog = screen.getByRole("dialog", { name: "Open external link?" });
    // The description is the dialog's accessible description, so a screen
    // reader hears the same promise.
    expect(dialog.getAttribute("aria-describedby")).toBeTruthy();
    expect(
      document.getElementById(dialog.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe(says);
  });
  it("the dialog offers exactly copy, cancel and open, and the link names its URL", () => {
    render(<ExternalLink href="https://example.com/x">example</ExternalLink>);
    const trigger = screen.getByRole("button", { name: "example" });
    expect(trigger.getAttribute("title")).toBe("https://example.com/x");
    fireEvent.click(trigger);
    expect(
      within(screen.getByRole("dialog"))
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Copy link", "Cancel", "Open link"]);
  });
  it("Copy link puts the URL on the clipboard, and a refusal is shown", async () => {
    const writeText = vi.fn().mockResolvedValueOnce(undefined);
    // jsdom has no clipboard; this stand-in is the only one a test touches.
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    onTestFinished(() => {
      Reflect.deleteProperty(navigator, "clipboard");
    });
    render(<ExternalLink href="https://example.com/c">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    fireEvent.click(screen.getByRole("button", { name: "Copy link" }));
    expect(writeText).toHaveBeenCalledExactlyOnceWith("https://example.com/c");
    expect(screen.queryByRole("alert")).toBeNull();
    writeText.mockRejectedValueOnce(new Error("clipboard denied"));
    fireEvent.click(screen.getByRole("button", { name: "Copy link" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "clipboard denied",
    );
    expect(openUrl).not.toHaveBeenCalled();
  });
  it("outside the native shell, a confirmed link opens in a new tab with no opener", async () => {
    native.shell = false;
    const open = vi.fn();
    vi.stubGlobal("open", open);
    render(<ExternalLink href="https://example.com/b">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    fireEvent.click(screen.getByRole("button", { name: "Open link" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(open).toHaveBeenCalledExactlyOnceWith(
      "https://example.com/b",
      "_blank",
      "noopener,noreferrer",
    );
    expect(openUrl).not.toHaveBeenCalled();
  });
});
