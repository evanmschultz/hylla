// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WrittenTime } from "./WrittenTime";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  usePreferencesStore.setState({ clockFormat: "24" });
});

describe("WrittenTime", () => {
  it("names the full recorded time for a screen reader", () => {
    vi.useFakeTimers();
    const now = new Date(2026, 9, 18, 14, 5);
    vi.setSystemTime(now);
    render(<WrittenTime at={now.toISOString()} />);
    const shown = screen.getByText("14:05");
    const time = shown.closest("time");
    expect(time?.getAttribute("datetime")).toBe(now.toISOString());
    expect(shown.getAttribute("aria-hidden")).toBe("true");
    const full = time?.querySelector(".sr-only")?.textContent;
    expect(full).toContain("2026");
    expect(full).toBe(time?.getAttribute("title"));
  });
  it("uses the chosen clock", () => {
    vi.useFakeTimers();
    const now = new Date(2026, 9, 18, 14, 5);
    vi.setSystemTime(now);
    usePreferencesStore.setState({ clockFormat: "12" });
    render(<WrittenTime at={now.toISOString()} />);
    expect(screen.getByText("2:05 PM")).toBeTruthy();
  });
  it("updates all visible times across midnight and releases the clock", () => {
    vi.useFakeTimers();
    const now = new Date(2026, 9, 18, 23, 59, 30);
    vi.setSystemTime(now);
    const view = render(
      <>
        <WrittenTime at={now.toISOString()} />
        <WrittenTime at={now.toISOString()} />
      </>,
    );
    expect(screen.getAllByText("23:59")).toHaveLength(2);
    expect(vi.getTimerCount()).toBe(1);
    act(() => vi.advanceTimersByTime(60_000));
    expect(screen.getAllByText("Yesterday 23:59")).toHaveLength(2);
    view.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
  it("reformats an already mounted time when the clock changes", () => {
    vi.useFakeTimers();
    const now = new Date(2026, 9, 18, 14, 5);
    vi.setSystemTime(now);
    render(<WrittenTime at={now.toISOString()} />);
    expect(screen.getByText("14:05")).toBeTruthy();
    act(() => usePreferencesStore.setState({ clockFormat: "12" }));
    expect(screen.queryByText("14:05")).toBeNull();
    expect(screen.getByText("2:05 PM")).toBeTruthy();
  });
  it("preserves an invalid recorded value in the exact-time details", () => {
    render(<WrittenTime at="not-a-date" />);
    const shown = screen.getAllByText("not-a-date");
    expect(shown).toHaveLength(2);
    expect(shown[0].closest("time")?.getAttribute("title")).toBe("not-a-date");
  });
  it("says when no time was recorded", () => {
    render(<WrittenTime at={null} />);
    expect(screen.getByText("Time not kept")).toBeTruthy();
  });
});
