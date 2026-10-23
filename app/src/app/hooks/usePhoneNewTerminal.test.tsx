// @vitest-environment jsdom

import {
  clearLinkNotices,
  linkNotices,
  setLinkStatus,
} from "@/lib/remote/linkStatus";
import { UNREACHABLE_WORDS } from "@/modules/terminal/lib/startOnDesktop";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The terminal engine listens for desktop events as it loads; no shell runs here.
mockIPC(() => undefined);
const { usePhoneNewTerminal } = await import("./usePhoneNewTerminal");

afterEach(() => {
  cleanup();
  clearLinkNotices();
  setLinkStatus("connecting");
});

describe("usePhoneNewTerminal", () => {
  // A tab made while the computer is out of reach is a row for a terminal that
  // does not exist: New makes none, and says why where it can be read.
  it("with the link away, New makes no tab and says why until the link is back", () => {
    setLinkStatus("lost");
    const open = vi.fn();
    const { result } = renderHook(() =>
      usePhoneNewTerminal(true, open, vi.fn()),
    );
    act(() => result.current());
    expect(open).not.toHaveBeenCalled();
    expect(linkNotices()).toEqual([UNREACHABLE_WORDS]);
    act(() => setLinkStatus("live"));
    expect(linkNotices()).toEqual([]);
  });

  it("with the link live, New makes the tab and says nothing", () => {
    setLinkStatus("live");
    const open = vi.fn();
    const { result } = renderHook(() =>
      usePhoneNewTerminal(true, open, vi.fn()),
    );
    act(() => result.current());
    expect(open).toHaveBeenCalledTimes(1);
    expect(linkNotices()).toEqual([]);
  });

  // The desktop makes its own shells: no link stands between it and them.
  it("off the phone, New always makes the tab", () => {
    setLinkStatus("lost");
    const open = vi.fn();
    const { result } = renderHook(() =>
      usePhoneNewTerminal(false, open, vi.fn()),
    );
    act(() => result.current());
    expect(open).toHaveBeenCalledTimes(1);
    expect(linkNotices()).toEqual([]);
  });
});
