// @vitest-environment jsdom
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import TextBoldIcon from "@hugeicons/core-free-icons/TextBoldIcon";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  KeyboardBar,
  useKeyboardKeys,
  useStandingKeys,
} from "./KeyboardKeysBar";
import type { KeyboardBarKeys } from "./keyboardKeys";
import { MobileShell } from "./MobileShell";

afterEach(() => {
  cleanup();
  delete document.documentElement.dataset.keyboardBar;
  document.documentElement.style.removeProperty("--keyboard-bar-height");
});

function Screen({
  keys,
  children,
}: {
  keys: KeyboardBarKeys;
  children: React.ReactNode;
}) {
  const declare = useKeyboardKeys(keys);
  return <div ref={declare}>{children}</div>;
}

const bar = () => screen.queryByRole("toolbar", { name: "Keyboard keys" });
const hide = () => screen.getByRole("button", { name: "Hide keyboard" });

/** Lets the bar read where focus went: it waits a turn after focus leaves. */
const settle = () =>
  act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });

/** A press as a finger makes one: down, then the click. */
function press(el: HTMLElement): void {
  fireEvent.pointerDown(el);
  fireEvent.mouseDown(el);
  fireEvent.click(el);
}

/**
 * The browser's ResizeObserver as the spec has it: a callback only when the
 * box each target is observed by changes. `content-box` is the default, and
 * padding is outside it. jsdom ships none, so this is the boundary.
 */
class SpecResizeObserver {
  static all: SpecResizeObserver[] = [];
  readonly boxes = new Map<Element, string>();
  constructor(private readonly callback: ResizeObserverCallback) {
    SpecResizeObserver.all.push(this);
  }
  observe(el: Element, options?: ResizeObserverOptions): void {
    this.boxes.set(el, options?.box ?? "content-box");
  }
  unobserve(el: Element): void {
    this.boxes.delete(el);
  }
  disconnect(): void {
    this.boxes.clear();
  }
  /** `el` changed only the boxes named. */
  static changed(el: Element, boxes: string[]): void {
    for (const o of SpecResizeObserver.all) {
      const box = o.boxes.get(el);
      if (box !== undefined && boxes.includes(box)) {
        o.callback([], o as unknown as ResizeObserver);
      }
    }
  }
}

describe("the bar's room on screen", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    SpecResizeObserver.all = [];
    delete document.documentElement.dataset.keyboard;
  });

  // The bar pads below itself for the home indicator until the keyboard is
  // up, then drops that padding. Only its padding changes, so a bar watched by
  // its content box keeps the taller height, and the screen ends a home
  // indicator's height above the bar, leaving an empty band between them.
  it("follows its padding dropping as the keyboard comes up", () => {
    vi.stubGlobal("ResizeObserver", SpecResizeObserver);
    let height = 90;
    const rect = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(() => ({ height }) as DOMRect);
    try {
      document.documentElement.dataset.keyboard = "closed";
      render(
        <>
          <KeyboardBar />
          <textarea aria-label="File" />
        </>,
      );
      act(() => screen.getByRole("textbox", { name: "File" }).focus());
      const root = document.documentElement.style;
      expect(root.getPropertyValue("--keyboard-bar-height")).toBe("90px");

      document.documentElement.dataset.keyboard = "open";
      height = 56;
      act(() =>
        SpecResizeObserver.changed(bar() as HTMLElement, ["border-box"]),
      );
      expect(root.getPropertyValue("--keyboard-bar-height")).toBe("56px");
    } finally {
      rect.mockRestore();
    }
  });
});

describe("the bar above the keyboard", () => {
  it("shows while a text field has focus, and its hide key lets the field go", async () => {
    render(
      <>
        <KeyboardBar />
        <input aria-label="Name" />
      </>,
    );
    const field = screen.getByRole("textbox", { name: "Name" });
    expect(bar()).toBeNull();
    act(() => field.focus());
    expect(bar()).not.toBeNull();
    expect(document.documentElement.dataset.keyboardBar).toBe("open");
    press(hide());
    expect(document.activeElement).not.toBe(field);
    await settle();
    expect(bar()).toBeNull();
    expect(document.documentElement.dataset.keyboardBar).toBeUndefined();
  });

  it("a key keeps the field focused and runs the screen's action", () => {
    const undo = vi.fn();
    render(
      <>
        <KeyboardBar />
        <Screen keys={[{ id: "undo", label: "Undo", run: undo }]}>
          <textarea aria-label="File" />
        </Screen>
      </>,
    );
    const field = screen.getByRole("textbox", { name: "File" });
    act(() => field.focus());
    const key = screen.getByRole("button", { name: "Undo" });
    // A key that took focus would put the keyboard away under the finger.
    expect(fireEvent.mouseDown(key)).toBe(false);
    fireEvent.click(key);
    expect(undo).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(field);
  });

  it("the nearest screen's keys apply, and a key follows its screen's state", () => {
    function Answer() {
      const [text, setText] = useState("");
      return (
        <Screen keys={[{ id: "outer", label: "Outer", run: () => {} }]}>
          <Screen
            keys={[
              {
                id: "send",
                label: "Send",
                disabled: text === "",
                run: () => {},
              },
            ]}
          >
            <textarea
              aria-label="Answer"
              value={text}
              onChange={(e) => setText(e.target.value)}
            />
          </Screen>
        </Screen>
      );
    }
    render(
      <>
        <KeyboardBar />
        <Answer />
      </>,
    );
    const field = screen.getByRole("textbox", { name: "Answer" });
    act(() => field.focus());
    expect(screen.queryByRole("button", { name: "Outer" })).toBeNull();
    const send = () =>
      screen.getByRole<HTMLButtonElement>("button", { name: "Send" });
    expect(send().disabled).toBe(true);
    fireEvent.change(field, { target: { value: "yes" } });
    expect(send().disabled).toBe(false);
  });

  it("stays for what a screen marks as keeping it, though no keyboard is up for it", async () => {
    render(
      <>
        <KeyboardBar />
        <Screen
          keys={[
            { id: "write", label: "Write", pressed: false, run: () => {} },
          ]}
        >
          <section
            aria-label="Preview"
            tabIndex={-1}
            data-keeps-keyboard-bar=""
          />
        </Screen>
      </>,
    );
    const preview = screen.getByRole("region", { name: "Preview" });
    act(() => preview.focus());
    expect(bar()).not.toBeNull();
    expect(
      screen
        .getByRole("button", { name: "Write" })
        .getAttribute("aria-pressed"),
    ).toBe("false");
    press(hide());
    await settle();
    expect(bar()).toBeNull();
  });

  it("names a key drawn as an icon by its label", () => {
    render(
      <>
        <KeyboardBar />
        <Screen
          keys={[
            { id: "bold", label: "Bold", icon: TextBoldIcon, run: () => {} },
          ]}
        >
          <textarea aria-label="Answer" />
        </Screen>
      </>,
    );
    act(() => screen.getByRole("textbox", { name: "Answer" }).focus());
    const key = screen.getByRole("button", { name: "Bold" });
    expect(key.textContent).toBe("");
    expect(key.getAttribute("title")).toBe("Bold");
  });

  it("stays away from a screen with its own keys, and from boxes with no keyboard", () => {
    render(
      <>
        <KeyboardBar />
        <Screen keys="own">
          <textarea aria-label="Compose" />
        </Screen>
        <textarea aria-label="Kept" readOnly />
        <input aria-label="Agree" type="checkbox" />
      </>,
    );
    for (const name of ["Compose", "Kept"]) {
      act(() => screen.getByRole("textbox", { name }).focus());
      expect(bar(), name).toBeNull();
    }
    act(() => screen.getByRole("checkbox", { name: "Agree" }).focus());
    expect(bar()).toBeNull();
  });

  it("goes when the field it was for leaves the screen", () => {
    function Card() {
      const [open, setOpen] = useState(true);
      const declare = useKeyboardKeys([
        { id: "send", label: "Send", run: () => setOpen(false) },
      ]);
      return open ? (
        <form ref={declare}>
          <textarea aria-label="Answer" />
        </form>
      ) : (
        <p>Sent</p>
      );
    }
    render(
      <>
        <KeyboardBar />
        <Card />
      </>,
    );
    act(() => screen.getByRole("textbox", { name: "Answer" }).focus());
    press(screen.getByRole("button", { name: "Send" }));
    expect(screen.getByText("Sent")).toBeTruthy();
    expect(bar()).toBeNull();
  });

  // Read-only, not disabled: a read-only box keeps focus in every engine,
  // where WebKit moves it off a disabled one, so focus staying is real here.
  it("goes while the box it is for is read-only, and comes back when it is writable again with focus still in it", () => {
    function Card({ locked }: { locked: boolean }) {
      const declare = useKeyboardKeys([
        { id: "write", label: "Write", run: () => {} },
      ]);
      return (
        <form ref={declare}>
          <textarea aria-label="Comment" readOnly={locked} />
        </form>
      );
    }
    const { rerender } = render(
      <>
        <KeyboardBar />
        <Card locked={false} />
      </>,
    );
    const field = screen.getByRole("textbox", { name: "Comment" });
    act(() => field.focus());
    expect(bar()).not.toBeNull();
    rerender(
      <>
        <KeyboardBar />
        <Card locked />
      </>,
    );
    expect(bar()).toBeNull();
    rerender(
      <>
        <KeyboardBar />
        <Card locked={false} />
      </>,
    );
    // No focus event comes: focus never left the box.
    expect(document.activeElement).toBe(field);
    expect(bar()).not.toBeNull();
  });

  it("stands aside while the box's text is sent, and comes back with focus still in it", () => {
    function Card({ sending }: { sending: boolean }) {
      const declare = useKeyboardKeys([
        { id: "write", label: "Write", run: () => {} },
      ]);
      return (
        <form ref={declare}>
          <textarea aria-label="Comment" aria-busy={sending || undefined} />
        </form>
      );
    }
    const { rerender } = render(
      <>
        <KeyboardBar />
        <Card sending={false} />
      </>,
    );
    const field = screen.getByRole("textbox", { name: "Comment" });
    act(() => field.focus());
    expect(bar()).not.toBeNull();
    rerender(
      <>
        <KeyboardBar />
        <Card sending />
      </>,
    );
    expect(bar()).toBeNull();
    rerender(
      <>
        <KeyboardBar />
        <Card sending={false} />
      </>,
    );
    expect(document.activeElement).toBe(field);
    expect(bar()).not.toBeNull();
  });

  it("the phone's shell draws the bar for the screens it holds, once", () => {
    render(
      <MobileShell>
        <input aria-label="Phone name" />
      </MobileShell>,
    );
    act(() => screen.getByRole("textbox", { name: "Phone name" }).focus());
    expect(
      screen.getAllByRole("toolbar", { name: "Keyboard keys" }),
    ).toHaveLength(1);
  });

  /**
   * The terminal's strip stands above the keyboard with its own key to hide
   * it. Seen on a simulator with the header's search focused over a terminal:
   * a second bar holding only that key stacked under the strip.
   */
  describe("beside a bar that already stands above the keyboard", () => {
    function Strip() {
      const stand = useStandingKeys();
      return (
        <div ref={stand} role="toolbar" aria-label="Terminal keys">
          <button type="button">Hide the terminal's keyboard</button>
        </div>
      );
    }

    it("draws no second bar for a field on the same screen", () => {
      function Page({ strip }: { strip: boolean }) {
        return (
          <>
            <KeyboardBar />
            <input aria-label="Search" />
            {strip ? <Strip /> : null}
          </>
        );
      }
      const { rerender } = render(<Page strip />);
      act(() => screen.getByRole("textbox", { name: "Search" }).focus());
      expect(bar()).toBeNull();
      expect(document.documentElement.dataset.keyboardBar).toBeUndefined();

      // With the strip gone, the field still gets a key to hide the keyboard.
      rerender(<Page strip={false} />);
      expect(bar()).not.toBeNull();
    });

    it("still draws one for a field in a panel over that screen", () => {
      render(
        <>
          <KeyboardBar />
          <Strip />
          <Sheet open>
            <SheetContent aria-describedby={undefined}>
              <SheetTitle>Card</SheetTitle>
              <textarea aria-label="Answer" />
            </SheetContent>
          </Sheet>
        </>,
      );
      act(() => screen.getByRole("textbox", { name: "Answer" }).focus());
      expect(bar()).not.toBeNull();
    });

    it("still draws a screen's own keys", () => {
      render(
        <>
          <KeyboardBar />
          <Strip />
          <Screen keys={[{ id: "undo", label: "Undo", run: () => {} }]}>
            <textarea aria-label="File" />
          </Screen>
        </>,
      );
      act(() => screen.getByRole("textbox", { name: "File" }).focus());
      expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
    });
  });

  it("a key pressed for a field in an open panel leaves the panel open", async () => {
    const onOpenChange = vi.fn();
    render(
      <>
        <KeyboardBar />
        <Sheet open onOpenChange={onOpenChange}>
          <SheetContent aria-describedby={undefined}>
            <SheetTitle>Card</SheetTitle>
            <textarea aria-label="Answer" />
          </SheetContent>
        </Sheet>
      </>,
    );
    const field = screen.getByRole("textbox", { name: "Answer" });
    act(() => field.focus());
    // Reachable, not hidden behind the panel from a screen reader.
    expect(bar()).not.toBeNull();
    // The panel starts hearing presses outside it a turn after it opens.
    await settle();
    press(hide());
    expect(onOpenChange).not.toHaveBeenCalled();
    expect(document.activeElement).not.toBe(field);
  });
});
