// @vitest-environment jsdom

import { createHyllaClient } from "@/lib/hylla";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render as renderInto,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  IMAGE_SIDE_MAX_PX,
  IMAGE_ZOOM_MAX,
  imageFit,
  imageZoomMax,
} from "./ImageView";
import { forgetLinkedFiles, linkFile } from "./lib/linkedFiles";
import { MediaView } from "./MediaView";

// The viewer, Hylla's own client and the theme run for real. Only the desktop
// answers, through Tauri's own IPC mock, at the true boundary.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

const render = (ui: ReactElement) =>
  renderInto(<ThemeProvider>{ui}</ThemeProvider>);

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const PATH = "/Users/someone/project/shots/0-intro.png";
/** The developer's own screenshot: a tall phone page. */
const NATURAL = { width: 1170, height: 3174 };
/** The room jsdom is told the view has; it lays nothing out itself. */
const ROOM = { width: 400, height: 800 };

let restore: (() => void)[] = [];
function stubGetter(proto: object, key: string, get: () => number): void {
  const was = Object.getOwnPropertyDescriptor(proto, key);
  Object.defineProperty(proto, key, { configurable: true, get });
  restore.push(() => {
    if (was) Object.defineProperty(proto, key, was);
  });
}

beforeEach(() => {
  vi.stubEnv("MODE", "mobile");
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      if (cmd === "hylla_attachment_read") {
        const { offset } = args as { offset: number };
        return PNG.slice(offset).buffer;
      }
      return null;
    },
    { shouldMockEvents: true },
  );
  URL.createObjectURL = vi.fn(() => "blob:hylla/0-intro");
  URL.revokeObjectURL = vi.fn();
  stubGetter(HTMLElement.prototype, "clientWidth", () => ROOM.width);
  stubGetter(HTMLElement.prototype, "clientHeight", () => ROOM.height);
  stubGetter(HTMLImageElement.prototype, "naturalWidth", () => NATURAL.width);
  stubGetter(HTMLImageElement.prototype, "naturalHeight", () => NATURAL.height);
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  forgetLinkedFiles();
  vi.unstubAllEnvs();
  for (const undo of restore.reverse()) undo();
  restore = [];
});

function linkFromCard(): void {
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  linkFile(PATH, {
    mediaType: "image/png",
    read: () => client.attachmentRead("attachment-1", PNG.byteLength),
  });
}

/** Opens the picture and lets it load at its natural size. */
async function openPicture(): Promise<{
  img: HTMLElement;
  stage: HTMLElement;
}> {
  linkFromCard();
  render(<MediaView path={PATH} kind="image" />);
  const img = await screen.findByRole("img", { name: "0-intro.png" });
  fireEvent.load(img);
  const stage = screen.getByTestId("image-stage");
  await waitFor(() => expect(img.style.width).not.toBe(""));
  return { img, stage };
}

const zoomOf = (stage: HTMLElement) => Number(stage.dataset.zoom);

function touch(
  el: Element,
  type: string,
  pointerId: number,
  x: number,
  y: number,
): void {
  el.dispatchEvent(
    new PointerEvent(type, {
      bubbles: true,
      cancelable: true,
      pointerId,
      pointerType: "touch",
      clientX: x,
      clientY: y,
    }),
  );
}

describe("how far a picture zooms", () => {
  it("fits the picture in its room and never enlarges a small one to fit", () => {
    expect(imageFit(NATURAL, { width: 368, height: 768 })).toBeCloseTo(
      768 / 3174,
    );
    expect(imageFit({ width: 16, height: 16 }, ROOM)).toBe(1);
    // Nothing measured yet: shown at its own size, never at zero.
    expect(imageFit(NATURAL, { width: 0, height: 0 })).toBe(1);
  });

  it("enlarges a small picture to fill a card file's screen, as Photos does (DL-677 item 1)", () => {
    // 16 by 16 in a 400 by 800 room: the narrower side decides.
    expect(
      imageFit({ width: 16, height: 16 }, { width: 400, height: 800 }, true),
    ).toBe(25);
    // A large one shrinks to fit exactly as before.
    expect(imageFit(NATURAL, { width: 368, height: 768 }, true)).toBeCloseTo(
      768 / 3174,
    );
    expect(imageFit(NATURAL, { width: 0, height: 0 }, true)).toBe(1);
  });

  it("stops where the picture's longest side would pass the bound, and always allows fit", () => {
    expect(imageZoomMax({ width: 186, height: 504 })).toBe(IMAGE_ZOOM_MAX);
    expect(imageZoomMax({ width: 300, height: 4096 })).toBe(
      IMAGE_SIDE_MAX_PX / 4096,
    );
    // Already past the bound at fit: fit is still allowed, nothing more.
    expect(imageZoomMax({ width: 300, height: IMAGE_SIDE_MAX_PX * 2 })).toBe(1);
  });
});

describe("a picture opened from a card (phone)", () => {
  it("claims the pinch for itself, so the page around it never zooms", async () => {
    const { img, stage } = await openPicture();
    const surface = stage.firstElementChild as HTMLElement;
    expect(surface.style.touchAction).toBe("pan-x pan-y");
    // No save-and-share sheet under a held finger mid-gesture.
    expect(img.classList.contains("[-webkit-touch-callout:none]")).toBe(true);
    expect(zoomOf(stage)).toBe(100);
  });

  it("zooms with a two-finger pinch, and one finger alone changes nothing", async () => {
    const { img, stage } = await openPicture();
    const surface = stage.firstElementChild as HTMLElement;
    const fitWidth = Number.parseFloat(img.style.width);
    touch(surface, "pointerdown", 1, 100, 300);
    touch(surface, "pointermove", 1, 60, 300);
    expect(zoomOf(stage)).toBe(100);
    touch(surface, "pointerdown", 2, 160, 300);
    act(() => touch(surface, "pointermove", 2, 260, 300));
    expect(zoomOf(stage)).toBe(200);
    expect(Number.parseFloat(img.style.width)).toBeCloseTo(fitWidth * 2);
    touch(surface, "pointerup", 2, 260, 300);
    touch(surface, "pointerup", 1, 60, 300);
  });

  it("never zooms past its bound however far the fingers spread", async () => {
    const { stage } = await openPicture();
    const surface = stage.firstElementChild as HTMLElement;
    touch(surface, "pointerdown", 1, 100, 300);
    touch(surface, "pointerdown", 2, 101, 300);
    act(() => touch(surface, "pointermove", 2, 5000, 300));
    expect(zoomOf(stage)).toBe(IMAGE_ZOOM_MAX * 100);
  });

  // WebKit delivers a finger's double tap here as `dblclick` (proved on the
  // simulator); the touches themselves must not act on it a second time.
  it("zooms in on a double tap, back to fit on the next, and only once each", async () => {
    const { stage } = await openPicture();
    const surface = stage.firstElementChild as HTMLElement;
    const doubleTap = (x: number) => {
      for (let i = 0; i < 2; i++) {
        touch(surface, "pointerdown", 7, x, 200);
        touch(surface, "pointerup", 7, x, 200);
      }
      fireEvent.doubleClick(surface, { clientX: x, clientY: 200 });
    };
    act(() => doubleTap(150));
    expect(zoomOf(stage)).toBe(250);
    act(() => doubleTap(151));
    expect(zoomOf(stage)).toBe(100);
  });

  it("zooms with WebKit's own pinch event and keeps it from zooming the page", async () => {
    const { stage } = await openPicture();
    const start = new Event("gesturestart", { cancelable: true });
    const change = Object.assign(
      new Event("gesturechange", { cancelable: true }),
      { scale: 3 },
    );
    act(() => {
      stage.dispatchEvent(start);
      stage.dispatchEvent(change);
    });
    expect(start.defaultPrevented).toBe(true);
    expect(change.defaultPrevented).toBe(true);
    expect(zoomOf(stage)).toBe(300);
  });

  // iOS sends a two-finger pinch as pointer events AND gesture events; the
  // fingers decide, and the gesture's own scale (3 here, to tell the two
  // apart) is not applied over them.
  it("acts on one pinch once when WebKit also sends its own pinch event", async () => {
    const { stage } = await openPicture();
    const surface = stage.firstElementChild as HTMLElement;
    touch(surface, "pointerdown", 1, 100, 300);
    touch(surface, "pointerdown", 2, 200, 300);
    act(() => {
      stage.dispatchEvent(new Event("gesturestart", { cancelable: true }));
      touch(surface, "pointermove", 2, 300, 300);
      stage.dispatchEvent(
        Object.assign(new Event("gesturechange", { cancelable: true }), {
          scale: 3,
        }),
      );
    });
    expect(zoomOf(stage)).toBe(200);
  });

  it("zooms by its buttons and keys, each named, and Fit goes back", async () => {
    const { stage } = await openPicture();
    const bar = screen.getByRole("toolbar", { name: "Picture controls" });
    fireEvent.click(within(bar).getByRole("button", { name: "Zoom in" }));
    expect(zoomOf(stage)).toBe(125);
    fireEvent.keyDown(stage, { key: "+" });
    expect(zoomOf(stage)).toBeCloseTo(156, 0);
    fireEvent.keyDown(stage, { key: "0" });
    expect(zoomOf(stage)).toBe(100);
    fireEvent.click(within(bar).getByRole("button", { name: "Zoom in" }));
    fireEvent.click(within(bar).getByRole("button", { name: "Fit" }));
    expect(zoomOf(stage)).toBe(100);
  });
});

describe("full screen", () => {
  it("opens over everything, closes by its one close control or Escape, and returns focus", async () => {
    await openPicture();
    const open = screen.getByRole("button", { name: "Full screen" });
    open.focus();
    fireEvent.click(open);
    const dialog = await screen.findByRole("dialog", { name: "0-intro.png" });
    expect(dialog.dataset.imageFullscreen).toBeDefined();
    expect(
      within(dialog).getByRole("img", { name: "0-intro.png" }),
    ).toBeTruthy();
    // lagom: one close control, never two.
    expect(
      within(dialog).getAllByRole("button", { name: /close/i }),
    ).toHaveLength(1);
    within(dialog).getByRole("button", { name: "Close full screen" });
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(open));
  });

  it("pinches in full screen as it does in place", async () => {
    await openPicture();
    fireEvent.click(screen.getByRole("button", { name: "Full screen" }));
    const dialog = await screen.findByRole("dialog", { name: "0-intro.png" });
    const img = within(dialog).getByRole("img", { name: "0-intro.png" });
    fireEvent.load(img);
    const stage = within(dialog).getByTestId("image-stage");
    const surface = stage.firstElementChild as HTMLElement;
    touch(surface, "pointerdown", 1, 100, 300);
    touch(surface, "pointerdown", 2, 200, 300);
    act(() => touch(surface, "pointermove", 2, 400, 300));
    expect(zoomOf(stage)).toBe(300);
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Close full screen" }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("a picture restored after a relaunch", () => {
  it("shows once it is opened from its card again, as the message says", async () => {
    render(<MediaView path={PATH} kind="image" />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/Open it from its card/);
    act(() => linkFromCard());
    expect(
      await screen.findByRole("img", { name: "0-intro.png" }),
    ).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
