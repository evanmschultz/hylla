// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ExternalLink } from "./ExternalLink";

const openUrl = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl }));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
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
  it("shows native failures and keeps the confirmation available to retry", async () => {
    openUrl.mockRejectedValue(new Error("opener unavailable"));
    render(<ExternalLink href="https://example.com">example</ExternalLink>);
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    fireEvent.click(screen.getByRole("button", { name: "Open link" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "opener unavailable",
    );
    expect(screen.getByRole("dialog")).toBeTruthy();
  });
});
