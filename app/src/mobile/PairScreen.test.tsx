// @vitest-environment jsdom

import { foldOpen } from "@/components/ui/fold-bar.test-support";
import { goBack, useBackSwipe } from "@/lib/back";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import type * as React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PairScreen, type Scanner } from "./PairScreen";

afterEach(cleanup);

function camera(over: Partial<Scanner> = {}): Scanner {
  return {
    scan: async () => "x",
    blocked: async () => false,
    openSettings: vi.fn(async () => {}),
    ...over,
  };
}

function show(
  props: Partial<React.ComponentProps<typeof PairScreen>> = {},
): void {
  render(
    <PairScreen
      onPair={async () => {}}
      onCancel={() => {}}
      error={null}
      scanner={camera()}
      {...props}
    />,
  );
}

/** Opens More from its bar, as a person does before using what it holds. */
function openMore(): void {
  fireEvent.click(screen.getByText("More"));
  expect(foldOpen(screen.getByTestId("pair-more"))).toBe(true);
}

/** Text a reader must get through before the first thing they can touch. */
function wordsBeforeFirstControl(main: HTMLElement): number {
  const control = main.querySelector("button, input");
  if (!control) throw new Error("no control on the pair screen");
  const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
  let words = 0;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (control.contains(n)) break;
    if (n.compareDocumentPosition(control) & Node.DOCUMENT_POSITION_PRECEDING)
      break;
    words += (n.textContent ?? "").trim().split(/\s+/).filter(Boolean).length;
  }
  return words;
}

/**
 * Every word actually on screen. A folded part's body is not on screen, so it
 * does not count — but its bar does. Counting the whole screen is what stops
 * prose being moved BELOW the first control to dodge the bound.
 */
function wordsOnScreen(main: HTMLElement): number {
  const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
  let words = 0;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if ((n.parentElement as Element | null)?.closest("[hidden]")) continue;
    words += (n.textContent ?? "").trim().split(/\s+/).filter(Boolean).length;
  }
  return words;
}

/** One finger in from the left edge and across, as the phone's back swipe. */
function swipeBack(): void {
  const send = (type: string, x: number) => {
    const e = new Event(type, { bubbles: true });
    const t = [{ clientX: x, clientY: 300 }];
    Object.assign(e, {
      touches: type === "touchend" ? [] : t,
      changedTouches: t,
    });
    document.body.dispatchEvent(e);
  };
  send("touchstart", 4);
  send("touchend", 200);
}

function SwipeShell({ children }: { children: React.ReactNode }) {
  useBackSwipe(true);
  return <>{children}</>;
}

describe("back on the pair screen", () => {
  it("is the swipe in from the left edge as well as the arrow", () => {
    const onBack = vi.fn();
    render(
      <SwipeShell>
        <PairScreen
          onPair={async () => {}}
          onCancel={() => {}}
          error={null}
          scanner={camera()}
          back={{ label: "Back", onBack }}
        />
      </SwipeShell>,
    );
    act(() => swipeBack());
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("takes no back while the computer's Allow is awaited, as the arrow is gone then", async () => {
    const onBack = vi.fn();
    render(
      <SwipeShell>
        <PairScreen
          onPair={() => new Promise(() => {})}
          onCancel={() => {}}
          error={null}
          scanner={camera()}
          back={{ label: "Back", onBack }}
        />
      </SwipeShell>,
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    expect(screen.getByRole("status").textContent).toBe("Connecting…");
    act(() => swipeBack());
    expect(onBack).not.toHaveBeenCalled();
  });

  it("takes no back when there is nowhere to go back to", () => {
    show();
    expect(goBack()).toBe(false);
  });
});

describe("the pair screen a reader meets first", () => {
  it("leads with Scan QR code, and nothing blocks it", () => {
    show();
    const main = screen.getByRole("main");
    const first = main.querySelector("button, input");
    expect({
      before: wordsBeforeFirstControl(main),
      first: first?.textContent,
      enabled: !(first as HTMLButtonElement).disabled,
    }).toEqual({ before: 10, first: "Scan QR code", enabled: true });
  });

  it("is short: one heading, one line, one button, and More", () => {
    show();
    expect(wordsOnScreen(screen.getByRole("main"))).toBeLessThanOrEqual(15);
  });

  it("keeps the phone's name and the paste field under More", () => {
    show();
    const more = screen.getByTestId("pair-more");
    expect({
      open: foldOpen(more),
      name: more.contains(screen.getByLabelText("Device name")),
      paste: more.contains(screen.getByLabelText(/pairing link/i)),
    }).toEqual({ open: false, name: true, paste: true });
  });

  it("says what the disabled Pair button is waiting for", () => {
    show();
    openMore();
    const pair = screen.getByRole("button", { name: "Pair" });
    const hintId = pair.getAttribute("aria-describedby");
    expect([
      pair.hasAttribute("disabled"),
      document.getElementById(hintId as string)?.textContent,
    ]).toEqual([true, "Paste the pairing link first."]);
  });

  // The link carries a one-time secret. A field drawn as dots still hands its
  // whole value to VoiceOver and every other accessibility client; the
  // platform's secure field is the one that reads them dots too.
  it("keeps the pasted link from accessibility tools, not just from sight", () => {
    show();
    const field = screen.getByLabelText(/pairing link/i) as HTMLInputElement;
    fireEvent.change(field, { target: { value: "http://10.0.0.2:4960/p#k" } });
    expect([field.type, field.getAttribute("autocomplete")]).toEqual([
      "password",
      "off",
    ]);
  });

  // The field shows only dots, so nothing on the glass says a second paste
  // landed after the first. Two links run together are a link no computer
  // made, refused every time as "not a Hylla pairing code".
  it("a second paste replaces the first, so the field always holds one link", async () => {
    const onPair = vi.fn(async (_link: string, _label: string) => {});
    show({ onPair });
    openMore();
    const field = screen.getByLabelText(/pairing link/i) as HTMLInputElement;
    const paste = (text: string) =>
      fireEvent.paste(field, { clipboardData: { getData: () => text } });
    const link = "http://10.0.0.2:4960/#v=2&k=aa";

    paste(link);
    expect(field.value).toBe(link);
    paste(`${link}\n`);
    expect(field.value).toBe(link);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pair" }));
    });
    expect(onPair.mock.calls[0][0]).toBe(link);
  });

  // The ruling: a refused link is spent. The field empties, so whatever lands
  // in it next, by a paste or by the keyboard's own insert, is the only link.
  it("a refused link leaves the field empty, so the next one is all it holds", async () => {
    const onPair = vi.fn(async (_link: string, _label: string) => {});
    show({ onPair, error: "That link is not a Hylla pairing link." });
    openMore();
    const first = "http://10.0.0.2:4960/#v=2&k=aa";
    const second = "http://10.0.0.2:4960/#v=2&k=bb";
    const field = () =>
      screen.getByLabelText(/pairing link/i) as HTMLInputElement;
    fireEvent.paste(field(), { clipboardData: { getData: () => first } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pair" }));
    });
    const after = field().value;
    // An insert with no paste event, as a keyboard's own paste can be.
    fireEvent.change(field(), {
      target: { value: `${field().value}${second}` },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pair" }));
    });
    expect({ after, sent: onPair.mock.calls.map((c) => c[0]) }).toEqual({
      after: "",
      sent: [first, second],
    });
  });

  it("uses the same pairing offer when scanning the Camera QR inside Hylla", async () => {
    const link = "http://192.168.1.20:4953/#v=2&k=key&p=secret&h=5000";
    const onPair = vi.fn(async () => {});
    show({
      onPair,
      scanner: camera({ scan: async () => `hylla://pair#${link}` }),
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    expect(onPair).toHaveBeenCalledWith(link, expect.any(String));
  });

  it("scans even with the name cleared, sending the platform name instead", async () => {
    const onPair = vi.fn(async (_link: string, _label: string) => {});
    show({ onPair, scanner: camera({ scan: async () => "LINK" }) });
    fireEvent.change(screen.getByLabelText("Device name"), {
      target: { value: "  " },
    });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });

    expect(onPair).toHaveBeenCalledWith("LINK", expect.stringMatching(/\S/));
  });
});

describe("while the computer decides", () => {
  it("shows the match code to check against the computer, and Cancel asks to stop", async () => {
    const onCancel = vi.fn();
    show({
      onPair: () => new Promise(() => {}),
      onCancel,
      matchCode: "482 913",
    });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    const main = screen.getByRole("main");
    const shown = {
      status: screen.getByRole("status").textContent,
      lines: [...main.querySelectorAll("p")].map((p) => p.textContent),
      words: wordsOnScreen(main),
    };
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    expect([shown, onCancel.mock.calls.length]).toEqual([
      {
        status: "Approve on your computer",
        lines: ["Allow it only if the computer shows:", "482 913"],
        words: 14,
      },
      1,
    ]);
  });

  it("says it is connecting until the code arrives, never an empty code", async () => {
    show({ onPair: () => new Promise(() => {}) });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });

    expect({
      status: screen.getByRole("status").textContent,
      code: screen.queryByTestId("pair-match-code"),
    }).toEqual({ status: "Connecting…", code: null });
  });
});

describe("a scan that fails", () => {
  // Seen on the simulator: a failed scan stacked above the next try's own
  // outcome, two errors of which only one was still true.
  it("a failed scan's line goes once a link is typed or a pairing starts", async () => {
    show({
      scanner: camera({ scan: async () => Promise.reject("no camera") }),
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    const failed = screen.queryByText(/Couldn't scan/) !== null;

    fireEvent.change(screen.getByLabelText(/pairing link/i), {
      target: { value: "http://x" },
    });

    expect([failed, screen.queryByText(/Couldn't scan/)]).toEqual([true, null]);
  });

  it("a blocked camera says so and opens Settings", async () => {
    const scanner = camera({
      scan: async () => {
        throw new Error("Permission denied");
      },
      blocked: async () => true,
    });
    show({ scanner });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    const said = screen.getByText("Camera blocked. Allow it in Settings.");
    fireEvent.click(screen.getByRole("button", { name: "Open Settings" }));

    expect([
      said.closest("[data-tone=error]") !== null,
      vi.mocked(scanner.openSettings).mock.calls.length,
    ]).toEqual([true, 1]);
  });
});
