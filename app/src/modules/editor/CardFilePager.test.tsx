// @vitest-environment jsdom

import { goBack, nextBackOrder, pushBack } from "@/lib/back";
import type { KanbanAttachment } from "@/lib/hylla";
import { DOUBLE_TAP_MS } from "@/mobile/tapToggle";
import { usePreferencesStore } from "@/modules/settings/preferences";
import type { Tab } from "@/modules/tabs";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EditorStack } from "./EditorStack";
import { CardFileHome } from "./lib/cardFileHome";
import { EDITOR_ZOOM_VAR } from "./lib/extensions";
import {
  askedCard,
  type CardFiles,
  forgetLinkedFiles,
  linkFile,
} from "./lib/linkedFiles";

// The editor stack, its views and the file viewer's controls run for real;
// only the desktop answers, through Tauri's own IPC mock. Installed before
// any module loads: some listen as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

function file(name: string, mediaType: string): KanbanAttachment {
  return {
    attachment_id: `att-${name}`,
    file_name: name,
    size: PNG.byteLength,
    sha256: "a".repeat(64),
    media_type: mediaType,
    author: "orchestrator",
  };
}

const FIRST = file("first.png", "image/png");
const SECOND = file("second.jpg", "image/jpeg");
const NOTES = file("notes.txt", "text/plain");
const CODE = file("steps.ts", "text/plain");
const FILES = [FIRST, SECOND, NOTES];
const path = (a: KanbanAttachment) => `/card/${a.file_name}`;
/** What the desktop's file read answers for each text file, by its name. */
const TEXTS: Record<string, string> = {
  "notes.txt": "the notes\n",
  // Three hits of "alpha", one per line, so an order can be read.
  "steps.ts":
    "const alpha1 = 1;\nconst alpha2 = 2;\nconst alpha3 = 3;\nconst beta = 4;\n",
};

beforeEach(() => {
  mockWindows("main");
  // The desktop's file read: the notes are text, a picture reads as binary.
  mockIPC(
    (cmd, args) => {
      if (cmd !== "fs_read_file") return null;
      const at = String((args as { path?: string }).path);
      const content = TEXTS[at.split("/").pop() ?? ""];
      return content !== undefined
        ? {
            kind: "text",
            content,
            size: content.length,
            mtime: 0,
            version: "v1",
          }
        : { kind: "binary", size: PNG.byteLength };
    },
    { shouldMockEvents: true },
  );
  URL.createObjectURL = vi.fn(() => "blob:hylla/picture");
  URL.revokeObjectURL = vi.fn();
  // jsdom lays nothing out; the editor measures text ranges as a browser's
  // would after a find brings a hit into view.
  Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
  Range.prototype.getBoundingClientRect ??= () => new DOMRect();
});
/** The editor's size settings as the tests found them. */
const SIZES = (({ editorFontOverride, editorFontSize }) => ({
  editorFontOverride,
  editorFontSize,
}))(usePreferencesStore.getState());
afterEach(async () => {
  cleanup();
  usePreferencesStore.setState(SIZES);
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  forgetLinkedFiles();
});

/**
 * Links `a` as its card links it on the phone; `open` is the card's own way
 * to open another of its files.
 */
function linkFromCard(
  a: KanbanAttachment,
  card: Partial<CardFiles> = {},
): CardFiles {
  const files: CardFiles = {
    attachment: a,
    files: FILES,
    turned: false,
    open: vi.fn(),
    stop: vi.fn(),
    ...card,
  };
  linkFile(path(a), {
    mediaType: a.media_type,
    read: async () => PNG.slice().buffer,
    card: files,
  });
  return files;
}

function show(a: KanbanAttachment): void {
  const tab: Tab = {
    id: 1,
    kind: "editor",
    spaceId: "s",
    title: a.file_name,
    path: path(a),
    dirty: false,
    preview: false,
  };
  render(
    <ThemeProvider>
      <EditorStack
        tabs={[tab]}
        activeId={1}
        onDirtyChange={() => {}}
        registerHandle={() => {}}
        onCloseTab={() => {}}
        onSetMarkdownView={() => {}}
      />
    </ThemeProvider>,
  );
}

/** One finger across `on` from `x0` to `x1`, as the page sees it. */
function swipe(on: Element, x0: number, x1: number): void {
  const send = (type: string, x: number) => {
    const e = new Event(type, { bubbles: true });
    const t = [{ clientX: x, clientY: 300 }];
    const down = type === "touchend" ? [] : t;
    Object.assign(e, {
      touches: down,
      // Read by the editor's own touch handling, as a browser fills it.
      targetTouches: down,
      changedTouches: t,
    });
    on.dispatchEvent(e);
  };
  act(() => {
    send("touchstart", x0);
    send("touchend", x1);
  });
}

/** One finger down and up on `on`, then the wait a double tap would take. */
async function tap(on: Element): Promise<void> {
  press(on);
  await act(() => new Promise((r) => setTimeout(r, DOUBLE_TAP_MS + 50)));
}

/** Two quick taps on `on`, then the wait. */
async function doubleTap(on: Element): Promise<void> {
  press(on);
  press(on);
  await act(() => new Promise((r) => setTimeout(r, DOUBLE_TAP_MS + 50)));
}

function press(on: Element): void {
  for (const type of ["pointerdown", "pointerup"]) {
    const e = new Event(type, { bubbles: true });
    Object.assign(e, { pointerId: 1, clientX: 200, clientY: 300 });
    act(() => {
      on.dispatchEvent(e);
    });
  }
}

/** Counts the times back is taken, as the app's back does. */
function watchBack(): { taken: () => number; stop: () => void } {
  let taken = 0;
  const stop = pushBack(nextBackOrder(), () => {
    taken += 1;
  });
  return { taken: () => taken, stop };
}

const pager = () => screen.getByTestId("card-file-pager");

describe("a card's file, open on the phone (DL-662, DL-664)", () => {
  it("says which of the card's files it is, and turns with Previous and Next", async () => {
    const card = linkFromCard(SECOND);
    show(SECOND);
    expect(
      await screen.findByRole("img", { name: "second.jpg" }, { timeout: 5000 }),
    ).toBeTruthy();
    expect(screen.getByTestId("card-file-position").textContent).toBe(
      "second.jpg, 2 of 3",
    );
    const next = screen.getByRole("button", { name: "Next file" });
    fireEvent.click(next);
    expect(card.open).toHaveBeenCalledWith(NOTES, next, "Next file");
    const previous = screen.getByRole("button", { name: "Previous file" });
    fireEvent.click(previous);
    expect(card.open).toHaveBeenLastCalledWith(
      FIRST,
      previous,
      "Previous file",
    );
  });

  it("a file turned to by Next takes focus on Next, as the hidden file had it", () => {
    linkFromCard(SECOND, { turned: true, focus: "Next file" });
    show(SECOND);
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Next file" }),
    );
  });

  it("brings focus to the turn's control once per open, not each time the file shows again", () => {
    linkFromCard(SECOND, { turned: true, focus: "Next file" });
    const tab = (id: number, a: KanbanAttachment): Tab => ({
      id,
      kind: "editor",
      spaceId: "s",
      title: a.file_name,
      path: path(a),
      dirty: false,
      preview: false,
    });
    const tabs = [tab(1, SECOND), tab(2, NOTES)];
    const stack = (activeId: number) => (
      <ThemeProvider>
        <EditorStack
          tabs={tabs}
          activeId={activeId}
          onDirtyChange={() => {}}
          registerHandle={() => {}}
          onCloseTab={() => {}}
          onSetMarkdownView={() => {}}
        />
      </ThemeProvider>
    );
    const view = render(stack(1));
    const next = within(pager()).getByRole("button", { name: "Next file" });
    expect(document.activeElement).toBe(next);
    // The person moves on, to another tab and back: the file shows again,
    // and focus is where they left it, not pulled back to Next.
    const elsewhere = document.createElement("button");
    document.body.append(elsewhere);
    elsewhere.focus();
    view.rerender(stack(2));
    view.rerender(stack(1));
    expect(document.activeElement).toBe(elsewhere);
    elsewhere.remove();
  });

  it("a swipe while a turn is under way steps on from the file being turned to", async () => {
    const turns: Array<() => void> = [];
    const card = linkFromCard(FIRST, {
      open: vi.fn(
        () => new Promise<void>((over) => turns.push(over)),
      ) as CardFiles["open"],
    });
    show(FIRST);
    const body = within(pager()).getByTestId("card-file-body");
    swipe(body, 300, 100);
    // Said at once, before the file turned to shows.
    expect(screen.getByTestId("card-file-position").textContent).toBe(
      "second.jpg, 2 of 3",
    );
    swipe(body, 300, 100);
    expect(vi.mocked(card.open).mock.calls.map((c) => c[0])).toEqual([
      SECOND,
      NOTES,
    ]);
    // At the last file, a third swipe has nowhere further to go.
    swipe(body, 300, 100);
    expect(card.open).toHaveBeenCalledTimes(2);
    // Every turn over and none shown (declined): back to this file's place.
    await act(async () => {
      for (const over of turns) over();
    });
    expect(screen.getByTestId("card-file-position").textContent).toBe(
      "first.png, 1 of 3",
    );
  });

  it("while a turn waits, the bar names the file turned to and shows it is opening, safe for reduced motion", async () => {
    const turns: Array<() => void> = [];
    linkFromCard(FIRST, {
      open: vi.fn(
        () => new Promise<void>((over) => turns.push(over)),
      ) as CardFiles["open"],
      markUp: vi.fn(),
    });
    show(FIRST);
    const bar = within(pager());
    expect(bar.getByRole("heading").textContent).toBe("first.png");
    expect(bar.queryByTestId("card-file-opening")).toBeNull();
    swipe(bar.getByTestId("card-file-body"), 300, 100);
    // Seen at once, not only heard: the name turned to, and a sign it opens.
    expect(bar.getByRole("heading").textContent).toBe("second.jpg");
    const opening = bar.getByTestId("card-file-opening");
    expect(opening.getAttribute("aria-label")).toBe("Opening second.jpg");
    expect(opening.getAttribute("class")).toContain(
      "motion-reduce:animate-none",
    );
    // Mark up would mark the file still under the bar, not the one named.
    expect(bar.queryByRole("button", { name: /^Mark up/ })).toBeNull();
    await act(async () => {
      for (const over of turns) over();
    });
    expect(bar.getByRole("heading").textContent).toBe("first.png");
    expect(bar.queryByTestId("card-file-opening")).toBeNull();
    expect(bar.getByRole("button", { name: "Mark up first.png" })).toBeTruthy();
  });

  it("back while a turn waits ends that turn, and its file never opens after", async () => {
    const turns: Array<() => void> = [];
    const card = linkFromCard(FIRST, {
      open: vi.fn(
        () => new Promise<void>((over) => turns.push(over)),
      ) as CardFiles["open"],
      stop: vi.fn(() => {
        for (const over of turns) over();
      }),
    });
    const tab = (id: number, a: KanbanAttachment): Tab => ({
      id,
      kind: "editor",
      spaceId: "s",
      title: a.file_name,
      path: path(a),
      dirty: false,
      preview: false,
    });
    const tabs = [tab(1, FIRST)];
    // The card's own tab is not an editor: back to it leaves none shown.
    const stack = (activeId: number) => (
      <ThemeProvider>
        <EditorStack
          tabs={tabs}
          activeId={activeId}
          onDirtyChange={() => {}}
          registerHandle={() => {}}
          onCloseTab={() => {}}
          onSetMarkdownView={() => {}}
        />
      </ThemeProvider>
    );
    const view = render(stack(1));
    swipe(within(pager()).getByTestId("card-file-body"), 300, 100);
    expect(card.open).toHaveBeenCalledTimes(1);
    expect(card.stop).not.toHaveBeenCalled();
    // Back: the card shows, and the file view with it is hidden.
    await act(async () => view.rerender(stack(99)));
    expect(card.stop).toHaveBeenCalledTimes(1);
    // The view no longer says a file is on its way.
    await act(async () => view.rerender(stack(1)));
    expect(screen.getByTestId("card-file-position").textContent).toBe(
      "first.png, 1 of 3",
    );
    expect(screen.queryByTestId("card-file-opening")).toBeNull();
    // Hidden with no turn waiting, there is nothing to end.
    await act(async () => view.rerender(stack(99)));
    expect(card.stop).toHaveBeenCalledTimes(1);
  });

  it("a turn declined or refused leaves the next file opened from the card where focus is", () => {
    linkFromCard(SECOND);
    show(SECOND);
    // The card's open is asked and nothing opens: the person declined to
    // trust the file, or its read was refused.
    fireEvent.click(screen.getByRole("button", { name: "Next file" }));
    fireEvent.click(screen.getByRole("button", { name: "Previous file" }));
    cleanup();
    linkFromCard(FIRST);
    show(FIRST);
    const nav = screen.getByRole("navigation", { name: "Card files" });
    expect(nav.contains(document.activeElement)).toBe(false);
  });

  it("goes nowhere past either end, saying so on the control", () => {
    const card = linkFromCard(NOTES);
    show(NOTES);
    const next = screen.getByRole("button", { name: "Next file" });
    expect(next.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(next);
    expect(card.open).not.toHaveBeenCalled();
  });

  it("a sideways swipe opens the next and previous file", async () => {
    const card = linkFromCard(SECOND);
    show(SECOND);
    const body = within(pager()).getByTestId("card-file-body");
    swipe(body, 300, 100);
    expect(card.open).toHaveBeenLastCalledWith(NOTES, body);
    swipe(body, 100, 300);
    expect(card.open).toHaveBeenLastCalledWith(FIRST, body);
  });

  it("a swipe back from the first file, and the back arrow, go back to the card", () => {
    const card = linkFromCard(FIRST);
    show(FIRST);
    const back = watchBack();
    swipe(within(pager()).getByTestId("card-file-body"), 100, 300);
    expect([back.taken(), vi.mocked(card.open).mock.calls.length]).toEqual([
      1, 0,
    ]);
    fireEvent.click(within(pager()).getByRole("button", { name: "Back" }));
    expect(back.taken()).toBe(2);
    back.stop();
  });

  it("a zoomed picture pans first, and turns only from its edge", async () => {
    const card = linkFromCard(FIRST);
    show(FIRST);
    const stage = await screen.findByTestId(
      "image-stage",
      {},
      { timeout: 5000 },
    );
    // Zoomed in: the picture is wider than its view, panned to the middle.
    stage.style.overflowX = "auto";
    Object.defineProperty(stage, "clientWidth", { value: 300 });
    Object.defineProperty(stage, "scrollWidth", { value: 900 });
    stage.scrollLeft = 300;
    const back = watchBack();
    const img = screen.getByRole("img", { name: "first.png" });
    swipe(img, 300, 100);
    swipe(img, 100, 300);
    expect([vi.mocked(card.open).mock.calls.length, back.taken()]).toEqual([
      0, 0,
    ]);
    stage.scrollLeft = 600;
    swipe(img, 300, 100);
    expect(card.open).toHaveBeenCalledWith(SECOND, expect.any(HTMLElement));
    back.stop();
  });

  it("a picture fills the whole screen with no frame, no zoom buttons and no Full screen of its own (DL-677 items 1, 2)", async () => {
    linkFromCard(FIRST);
    show(FIRST);
    const img = await screen.findByRole(
      "img",
      { name: "first.png" },
      { timeout: 5000 },
    );
    // Over the whole screen, the app's own bars included.
    expect(pager().className.split(/\s+/)).toEqual(
      expect.arrayContaining(["fixed", "inset-x-0", "z-40"]),
    );
    // Pinch and double tap alone: no buttons, no toolbar, no frame.
    for (const name of ["Zoom in", "Zoom out", "Fit", "Full screen"]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }
    expect(
      screen.queryByRole("toolbar", { name: "Picture controls" }),
    ).toBeNull();
    for (const frame of ["border", "rounded-md", "shadow-sm"]) {
      expect(img.className.split(/\s+/)).not.toContain(frame);
    }
    // Nothing between the picture and the screen's edge.
    expect((img.parentElement as HTMLElement).style.padding).toBe("0px");
    // A picture has no words, so no Find.
    expect(
      screen.queryByRole("button", { name: "Find in this file" }),
    ).toBeNull();
  });

  it("a single tap shows the controls and another hides them; a double tap is the zoom's (DL-677 item 1)", async () => {
    linkFromCard(FIRST, { markUp: vi.fn() });
    show(FIRST);
    await screen.findByRole("img", { name: "first.png" }, { timeout: 5000 });
    const body = within(pager()).getByTestId("card-file-body");
    const stage = within(pager()).getByTestId("image-stage");
    // Opened edge to edge, controls hidden; still there for a screen reader.
    expect(pager().dataset.controls).toBe("hidden");
    expect(
      within(pager()).getByRole("button", { name: "Mark up first.png" }),
    ).toBeTruthy();
    // The file's box never changes for the controls: they float over it.
    const box = body.className;
    await tap(stage);
    expect(pager().dataset.controls).toBe("shown");
    expect(body.className).toBe(box);
    await tap(stage);
    expect(pager().dataset.controls).toBe("hidden");
    // Two taps close together zoom; they show nothing.
    await doubleTap(stage);
    expect(pager().dataset.controls).toBe("hidden");
    // A press on a control is the control's, not a tap on the file.
    await tap(within(pager()).getByRole("button", { name: "Back" }));
    expect(pager().dataset.controls).toBe("hidden");
  });

  it("a text file can be searched: hits counted N of M, next and previous wrap (DL-677 item 5)", async () => {
    linkFromCard(NOTES);
    show(NOTES);
    await vi.waitFor(() =>
      expect(pager().querySelector(".cm-content")?.textContent ?? "").toContain(
        "the notes",
      ),
    );
    fireEvent.click(
      await within(pager()).findByRole("button", { name: "Find in this file" }),
    );
    // Find keeps the controls in view while it is open.
    expect(pager().dataset.controls).toBe("shown");
    const box = within(pager()).getByRole("searchbox", {
      name: "Find in this file",
    });
    fireEvent.change(box, { target: { value: "e" } });
    const count = within(pager()).getByTestId("find-count");
    await vi.waitFor(() => expect(count.textContent).toBe("1 of 2"));
    fireEvent.click(
      within(pager()).getByRole("button", { name: "Next match" }),
    );
    await vi.waitFor(() => expect(count.textContent).toBe("2 of 2"));
    fireEvent.keyDown(box, { key: "Enter" });
    await vi.waitFor(() => expect(count.textContent).toBe("1 of 2"));
    fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    await vi.waitFor(() => expect(count.textContent).toBe("2 of 2"));
    fireEvent.change(box, { target: { value: "zebra" } });
    await vi.waitFor(() => expect(count.textContent).toBe("No matches"));
    // Meaning search is never faked: absent, with the reason in one line.
    expect(within(pager()).getByTestId("find-meaning").textContent).toBe(
      "Meaning search is not offered: Hylla cannot yet tell if this file has embeddings.",
    );
    fireEvent.click(
      within(pager()).getByRole("button", { name: "Close find" }),
    );
    expect(within(pager()).queryByTestId("find-bar")).toBeNull();
  });

  it("Previous steps back through three hits in order and wraps from the first to the last (DL-677 item 5)", async () => {
    linkFromCard(CODE, { files: [...FILES, CODE] });
    show(CODE);
    await vi.waitFor(() =>
      expect(pager().querySelector(".cm-content")?.textContent ?? "").toContain(
        "alpha3",
      ),
    );
    fireEvent.click(
      await within(pager()).findByRole("button", { name: "Find in this file" }),
    );
    const box = within(pager()).getByRole("searchbox", {
      name: "Find in this file",
    });
    fireEvent.change(box, { target: { value: "alpha" } });
    const count = within(pager()).getByTestId("find-count");
    // The line the current hit is boxed on.
    const currentLine = () =>
      pager().querySelector(".cm-hylla-find-current")?.closest(".cm-line")
        ?.textContent;
    await vi.waitFor(() => expect(count.textContent).toBe("1 of 3"));
    expect(currentLine()).toBe("const alpha1 = 1;");
    const previous = within(pager()).getByRole("button", {
      name: "Previous match",
    });
    const next = within(pager()).getByRole("button", { name: "Next match" });
    // Before the first is the last, then each one before it.
    const steps: [HTMLElement, string, string][] = [
      [previous, "3 of 3", "const alpha3 = 3;"],
      [previous, "2 of 3", "const alpha2 = 2;"],
      [previous, "1 of 3", "const alpha1 = 1;"],
      [next, "2 of 3", "const alpha2 = 2;"],
      [next, "3 of 3", "const alpha3 = 3;"],
      [next, "1 of 3", "const alpha1 = 1;"],
    ];
    for (const [button, label, line] of steps) {
      fireEvent.click(button);
      await vi.waitFor(() => expect(count.textContent).toBe(label));
      expect(currentLine()).toBe(line);
    }
  });

  it("a code file opens to be read: no field, so a tap is the viewer's; Edit makes it typed in, Done ends that (DL-677)", async () => {
    const card = linkFromCard(CODE, { files: [...FILES, CODE] });
    show(CODE);
    const content = await vi.waitFor(() => {
      const el = pager().querySelector<HTMLElement>(".cm-content");
      expect(el?.textContent ?? "").toContain("alpha1");
      return el as HTMLElement;
    });
    // No field: nothing to place a caret in, so no keyboard comes up.
    expect(content.getAttribute("contenteditable")).toBe("false");
    expect(content.getAttribute("aria-readonly")).toBe("true");
    // No caret drawn where nothing can be typed.
    const cursors = pager().querySelector<HTMLElement>(".cm-cursorLayer");
    expect(cursors && getComputedStyle(cursors).display).toBe("none");
    // A tap on the words shows the controls, and another hides them.
    await tap(content);
    expect(pager().dataset.controls).toBe("shown");
    await tap(content);
    expect(pager().dataset.controls).toBe("hidden");
    // A swipe on the words still turns the file.
    swipe(content, 100, 300);
    expect(card.open).toHaveBeenLastCalledWith(NOTES, expect.any(HTMLElement));
    // Edit, from the controls: the text takes typing and the caret.
    const edit = within(pager()).getByRole("button", {
      name: "Edit steps.ts",
    });
    expect(edit.textContent).toBe("Edit");
    fireEvent.click(edit);
    expect(content.getAttribute("contenteditable")).toBe("true");
    expect(document.activeElement).toBe(content);
    expect(cursors && getComputedStyle(cursors).display).not.toBe("none");
    // While typing, the controls stay so Done is always in reach.
    expect(pager().dataset.controls).toBe("shown");
    const done = within(pager()).getByRole("button", {
      name: "Done editing steps.ts",
    });
    expect(done.textContent).toBe("Done");
    fireEvent.click(done);
    expect(content.getAttribute("contenteditable")).toBe("false");
    expect(document.activeElement).not.toBe(content);
    expect(
      within(pager()).getByRole("button", { name: "Edit steps.ts" }),
    ).toBeTruthy();
  });

  it("a code file that was being edited opens to be read again once left", async () => {
    linkFromCard(CODE, { files: [...FILES, CODE] });
    const tab: Tab = {
      id: 1,
      kind: "editor",
      spaceId: "s",
      title: CODE.file_name,
      path: path(CODE),
      dirty: false,
      preview: false,
    };
    const stack = (activeId: number) => (
      <ThemeProvider>
        <EditorStack
          tabs={[tab]}
          activeId={activeId}
          onDirtyChange={() => {}}
          registerHandle={() => {}}
          onCloseTab={() => {}}
          onSetMarkdownView={() => {}}
        />
      </ThemeProvider>
    );
    const view = render(stack(1));
    const content = await vi.waitFor(() => {
      const el = pager().querySelector<HTMLElement>(".cm-content");
      expect(el?.textContent ?? "").toContain("alpha1");
      return el as HTMLElement;
    });
    fireEvent.click(
      within(pager()).getByRole("button", { name: "Edit steps.ts" }),
    );
    expect(content.getAttribute("contenteditable")).toBe("true");
    view.rerender(stack(2));
    view.rerender(stack(1));
    expect(content.getAttribute("contenteditable")).toBe("false");
  });

  it("a card's code carries only its pinch, never a size of its own (DL-677 item 2)", async () => {
    linkFromCard(CODE, { files: [...FILES, CODE] });
    show(CODE);
    const host = await vi.waitFor(() => {
      const el = pager().querySelector<HTMLElement>("[data-text-zoom]");
      expect(el?.style.getPropertyValue(EDITOR_ZOOM_VAR)).toBe("1");
      return el as HTMLElement;
    });
    // The size stays the settings' own, read from the root, so a new
    // setting shows pinched or not; computed sizes are the browser tier's.
    expect(host.style.getPropertyValue("--editor-font-size")).toBe("");
  });

  it("any other editor draws at the setting itself, with no size or zoom of its own and editable as ever", async () => {
    usePreferencesStore.setState({
      editorFontOverride: true,
      editorFontSize: 12,
    });
    // Opened as any file is, not from a card.
    show(CODE);
    const content = await vi.waitFor(() => {
      const el = document.querySelector<HTMLElement>(".cm-content");
      expect(el?.textContent ?? "").toContain("alpha1");
      return el as HTMLElement;
    });
    expect(screen.queryByTestId("card-file-pager")).toBeNull();
    const host = document.querySelector<HTMLElement>("[data-text-zoom]");
    const own = () =>
      [EDITOR_ZOOM_VAR, "--editor-font-size"].map((v) =>
        host?.style.getPropertyValue(v),
      );
    expect(own()).toEqual(["", ""]);
    act(() => usePreferencesStore.setState({ editorFontSize: 18 }));
    expect(own()).toEqual(["", ""]);
    expect(content.getAttribute("contenteditable")).toBe("true");
    expect(screen.queryByRole("button", { name: /^Edit / })).toBeNull();
  });

  it("Mark up is offered where the card can mark the file up", () => {
    const markUp = vi.fn();
    linkFromCard(FIRST, { markUp });
    show(FIRST);
    fireEvent.click(screen.getByRole("button", { name: "Mark up first.png" }));
    expect(markUp).toHaveBeenCalledTimes(1);
  });

  it("a text file turns the same way, in the app's own editor, with no Mark up", async () => {
    linkFromCard(NOTES);
    show(NOTES);
    expect(screen.getByTestId("card-file-position").textContent).toBe(
      "notes.txt, 3 of 3",
    );
    expect(screen.queryByRole("button", { name: /^Mark up/ })).toBeNull();
    await vi.waitFor(() =>
      expect(pager().querySelector(".cm-content")?.textContent ?? "").toContain(
        "the notes",
      ),
    );
    // The text is named by its file, never an empty name over its words.
    expect(
      screen.getByRole("textbox", { name: "notes.txt" }).classList,
    ).toContain("cm-content");
  });

  it("a card's file whose card is gone, as after a relaunch, shows with its name and a way back to the board", async () => {
    linkFile(path(FIRST), {
      mediaType: "image/png",
      read: async () => PNG.slice().buffer,
      attachment: FIRST,
    });
    const board = vi.fn();
    const tab: Tab = {
      id: 1,
      kind: "editor",
      spaceId: "s",
      title: FIRST.file_name,
      path: path(FIRST),
      dirty: false,
      preview: false,
    };
    render(
      <ThemeProvider>
        <CardFileHome.Provider value={board}>
          <EditorStack
            tabs={[tab]}
            activeId={1}
            onDirtyChange={() => {}}
            registerHandle={() => {}}
            onCloseTab={() => {}}
            onSetMarkdownView={() => {}}
          />
        </CardFileHome.Provider>
      </ThemeProvider>,
    );
    const view = screen.getByRole("region", { name: "first.png" });
    expect(
      within(view).getByRole("heading", { name: "first.png" }),
    ).toBeTruthy();
    expect(
      await within(view).findByRole(
        "img",
        { name: "first.png" },
        { timeout: 5000 },
      ),
    ).toBeTruthy();
    // No card to turn through: no Previous, Next or place.
    expect(
      within(view).queryByRole("button", { name: "Next file" }),
    ).toBeNull();
    fireEvent.click(within(view).getByRole("button", { name: "Back" }));
    expect(board).toHaveBeenCalledTimes(1);
    // The back swipe from the left edge goes the same way.
    expect(goBack()).toBe(true);
    expect(board).toHaveBeenCalledTimes(2);
  });

  // After a relaunch the card is not open: the file shown asks for it, so
  // the board opens it underneath and links the file to it again (S9).
  it("a card's file brought back by a relaunch asks for its card while shown", () => {
    linkFile(path(FIRST), {
      mediaType: "image/png",
      read: async () => PNG.slice().buffer,
      attachment: FIRST,
      cardId: "card-1",
    });
    expect(askedCard()).toBeNull();
    show(FIRST);
    expect(askedCard()).toBe("card-1");
  });

  it("back from a card's file with nothing before it, as after a relaunch, goes to the board where its card is", () => {
    linkFromCard(FIRST);
    const board = vi.fn();
    const tab: Tab = {
      id: 1,
      kind: "editor",
      spaceId: "s",
      title: FIRST.file_name,
      path: path(FIRST),
      dirty: false,
      preview: false,
    };
    render(
      <ThemeProvider>
        <CardFileHome.Provider value={board}>
          <EditorStack
            tabs={[tab]}
            activeId={1}
            onDirtyChange={() => {}}
            registerHandle={() => {}}
            onCloseTab={() => {}}
            onSetMarkdownView={() => {}}
          />
        </CardFileHome.Provider>
      </ThemeProvider>,
    );
    fireEvent.click(
      within(pager()).getAllByRole("button", { name: "Back" })[0],
    );
    expect(board).toHaveBeenCalledTimes(1);
  });

  it("a card's file whose card is gone marks itself shown only while it is, so the tab bar steps aside", () => {
    linkFile(path(FIRST), {
      mediaType: "image/png",
      read: async () => PNG.slice().buffer,
      attachment: FIRST,
    });
    const tab: Tab = {
      id: 1,
      kind: "editor",
      spaceId: "s",
      title: FIRST.file_name,
      path: path(FIRST),
      dirty: false,
      preview: false,
    };
    const stack = (activeId: number) => (
      <ThemeProvider>
        <EditorStack
          tabs={[tab]}
          activeId={activeId}
          onDirtyChange={() => {}}
          registerHandle={() => {}}
          onCloseTab={() => {}}
          onSetMarkdownView={() => {}}
        />
      </ThemeProvider>
    );
    const view = render(stack(1));
    const alone = screen.getByTestId("card-file-alone");
    expect(alone.hasAttribute("data-card-file-shown")).toBe(true);
    // What the phone's tab bar reads (`PhoneTabBar`): one file view shown.
    expect(document.querySelectorAll("[data-card-file-shown]")).toHaveLength(1);
    view.rerender(stack(2));
    expect(
      screen
        .getByTestId("card-file-alone")
        .hasAttribute("data-card-file-shown"),
    ).toBe(false);
  });

  it("shows any other file as it is, a picture with its Full screen", async () => {
    linkFile(path(FIRST), {
      mediaType: "image/png",
      read: async () => PNG.slice().buffer,
    });
    show(FIRST);
    expect(screen.queryByTestId("card-file-pager")).toBeNull();
    expect(screen.queryByRole("button", { name: "Next file" })).toBeNull();
    expect(
      await screen.findByRole(
        "button",
        { name: "Full screen" },
        { timeout: 5000 },
      ),
    ).toBeTruthy();
  });
});
