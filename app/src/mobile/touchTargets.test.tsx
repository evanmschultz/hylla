// @vitest-environment jsdom

import { SidebarRail } from "@/modules/sidebar/SidebarRail";
import type { SidebarRailItem } from "@/modules/sidebar/types";
import { FolderGitTwoIcon, FolderTreeIcon } from "@hugeicons/core-free-icons";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LockScreen } from "./LockScreen";
import { PairScreen } from "./PairScreen";

/**
 * A FINGER NEEDS 44 PT ON THE GLASS. The one size that keeps 44 pt at every
 * page zoom is `--touch-target`; a fixed `h-10` or `min-h-11` measured 38 and
 * 42 pt under the phone's zoom, so a control passes only when its height reads
 * the variable.
 */
const TOUCH = /^(?:min-)?(?:h|size)-\(--touch-target\)$/;

function touchSized(el: Element): boolean {
  return (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => TOUCH.test(c));
}

afterEach(cleanup);

describe("the instrument", () => {
  it("passes the touch size and refuses a fixed one", () => {
    const at = (cls: string) => {
      const el = document.createElement("button");
      el.className = cls;
      return touchSized(el);
    };
    expect(at("h-(--touch-target) px-2")).toBe(true);
    expect(at("flex min-h-(--touch-target)")).toBe(true);
    expect(at("min-h-11")).toBe(false);
    expect(at("h-10 px-4")).toBe(false);
    expect(at("h-(--touch-target-x)")).toBe(false);
  });
});

describe("the pair screen", () => {
  const scanner = {
    scan: async () => "http://link",
    blocked: async () => false,
    openSettings: async () => {},
  };

  it("sizes Scan QR code, More, both fields and Pair for a finger", () => {
    render(
      <PairScreen
        onPair={async () => {}}
        onCancel={() => {}}
        error={null}
        scanner={scanner}
      />,
    );
    const more = screen.getByText("More");
    (more.closest("details") as HTMLDetailsElement).open = true;
    const controls = {
      scan: screen.getByRole("button", { name: "Scan QR code" }),
      more,
      name: screen.getByLabelText("Device name"),
      link: screen.getByLabelText("No camera? Paste the pairing link"),
      pair: screen.getByRole("button", { name: "Pair" }),
    };
    const small = Object.entries(controls)
      .filter(([, el]) => !touchSized(el))
      .map(([k]) => k);
    expect(small).toEqual([]);
  });

  it("marks More as a disclosure, turned once it is open", () => {
    render(
      <PairScreen
        onPair={async () => {}}
        onCancel={() => {}}
        error={null}
        scanner={scanner}
      />,
    );
    const summary = screen.getByText("More").closest("summary") as HTMLElement;
    const marker = summary.querySelector("[data-disclosure-marker]");
    // Drawn, never a character: iOS shows ▶ as a colour emoji tile, which
    // ignores the text colour and reads as a sticker, not a control.
    expect({
      drawn: marker?.querySelector("svg") !== null,
      glyph: marker?.textContent,
      hidden: marker?.getAttribute("aria-hidden"),
    }).toEqual({ drawn: true, glyph: "", hidden: "true" });
    const turned = () =>
      (marker?.getAttribute("class") ?? "").split(/\s+/).includes("rotate-90");
    expect(turned()).toBe(false);
    const details = summary.closest("details") as HTMLDetailsElement;
    act(() => {
      details.open = true;
      details.dispatchEvent(new Event("toggle"));
    });
    expect(turned()).toBe(true);
    expect(touchSized(summary)).toBe(true);
  });

  it("sizes Open Settings for a finger when the camera is blocked", async () => {
    render(
      <PairScreen
        onPair={async () => {}}
        onCancel={() => {}}
        error={null}
        scanner={{
          scan: async () => {
            throw new Error("camera denied");
          },
          blocked: async () => true,
          openSettings: async () => {},
        }}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    expect(
      touchSized(screen.getByRole("button", { name: "Open Settings" })),
    ).toBe(true);
  });

  it("sizes Cancel for a finger while it waits", async () => {
    render(
      <PairScreen
        onPair={() => new Promise(() => {})}
        onCancel={() => {}}
        error={null}
        scanner={scanner}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Scan QR code" }));
    });
    expect(touchSized(screen.getByRole("button", { name: "Cancel" }))).toBe(
      true,
    );
  });
});

describe("the lock screen", () => {
  it("sizes Unlock for a finger", () => {
    render(
      <LockScreen host="mac" error={null} busy={false} onUnlock={() => {}} />,
    );
    expect(touchSized(screen.getByRole("button", { name: "Unlock" }))).toBe(
      true,
    );
  });
});

describe("the sidebar's tabs", () => {
  const panels: SidebarRailItem[] = [
    { id: "explorer", label: "Files", icon: FolderTreeIcon },
    { id: "source-control", label: "Source Control", icon: FolderGitTwoIcon },
  ];

  it("are finger size in the phone's drawer", () => {
    render(
      <SidebarRail
        panels={panels}
        activeView="explorer"
        onSelectView={() => {}}
        label="Sidebar"
        fit="wrap"
      />,
    );
    for (const name of ["Files", "Source Control"]) {
      expect(touchSized(screen.getByRole("button", { name })), name).toBe(true);
    }
  });

  it("keep the desktop's size where a pointer uses them", () => {
    render(
      <SidebarRail
        panels={panels}
        activeView="explorer"
        onSelectView={() => {}}
        label="Sidebar"
        fit="collapse"
      />,
    );
    expect(touchSized(screen.getByRole("button", { name: "Files" }))).toBe(
      false,
    );
  });
});
