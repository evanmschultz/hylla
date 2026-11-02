// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import {
  handwriting,
  INK_AVAILABLE,
  INK_WRITE,
} from "@/features/ink/handwriting";
import { LeftInkAlerts, PICTURE_HOLDS_SEND } from "@/features/ink/InkSays";
import { resetKeptInkForTests, sentWithInk } from "@/features/ink/keptInk";
import { useLeftInk } from "@/features/ink/leftInk";
import type { LinkRequest, SavedAttachment } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { StrictMode, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import { type Answer, desktop } from "./desktop.test-support";
import { linksInText } from "./LinkPicker";
import { viewMentions } from "./mentionView";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
});

/** The desktop command that reads `input.handwriting`. */
const SETTING = "hylla_handwriting_settings";

/** Spelled here, so a test reads the name the plugin registers. */
const INK_READ = "plugin:hylla-markup|ink_read";
const INK_DISCARD = "plugin:hylla-markup|ink_discard";

const INK_PATH = "/data/ink/ink-1.png";

/** A picture the fake desktop reads as a PNG, as the real one reads the bytes. */
const PNG = Uint8Array.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3,
]);

/** The plugin's refusal of a kept picture no longer on the iPad. */
const READ_REFUSED = {
  code: "inkGone",
  message: "The kept picture is gone from this iPad.",
};

const PLANNER: LinkRequest = {
  key: "r1",
  target: { kind: "person", name: "planner" },
};

const CARD_LINK: LinkRequest = {
  key: "r2",
  target: { kind: "card", id: "hylla.work@main/card/target" },
};

/** Words found in no fixture, so counting them counts landings. */
const WORDS = "penwords";

afterEach(() => {
  cleanup();
  clearMocks();
  useWorkingFolder.getState().set(null);
  useLeftInk.setState({ left: [] });
  resetKeptInkForTests();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  // biome-ignore lint/suspicious/noExplicitAny: jsdom has no execCommand of its own.
  delete (document as any).execCommand;
  delete document.documentElement.dataset.keyboardBar;
});

interface Opening {
  device?: string;
  build?: "mobile" | "desktop";
  text?: string;
  links?: LinkRequest[];
  picked?: string[];
  closed?: boolean;
  withoutFiles?: boolean;
  withBar?: boolean;
  /** Send waits on written text, as a card's own forms hold it. */
  emptyHoldsSend?: boolean;
  /** As `mobile/main.tsx` mounts the app, so effects run, clean up and run again. */
  strict?: boolean;
  write?: Answer;
  setting?: Answer;
  read?: Answer;
}

/**
 * Every command the page sends from here on. The test desktop is asked by
 * command name, so it cannot show a command nobody thought to name, and it
 * refuses that command in a way the page may swallow.
 */
function heardCommands(): string[] {
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, ...rest: unknown[]) => unknown;
      };
    }
  ).__TAURI_INTERNALS__;
  const answering = internals.invoke;
  const heard: string[] = [];
  internals.invoke = (cmd, ...rest) => {
    heard.push(cmd);
    return answering(cmd, ...rest);
  };
  return heard;
}

/** A pad that stays open until the test ends it, so the box can change meanwhile. */
function padLeftOpen() {
  let end: (written: { text: string; inkPath?: string }) => void = () => {};
  return {
    write: () =>
      new Promise((resolve) => {
        end = resolve;
      }),
    end: (written: { text: string; inkPath?: string }) => end(written),
  };
}

/** The real Composer in a host that holds its state, as a card's form does. */
function open({
  device = "iPad",
  build = "mobile",
  text: startText = "Before selected after",
  links: startLinks = [],
  picked: startPicked = ["lead"],
  closed: startClosed = false,
  withoutFiles = false,
  withBar = false,
  emptyHoldsSend = false,
  strict = false,
  write = () => ({ text: "written" }),
  setting = () => ({ keep_ink: false }),
  // Refused unless a test says otherwise, so a test about the picture's other
  // ends meets one that stays with the box.
  read = () => {
    throw READ_REFUSED;
  },
}: Opening = {}) {
  if (build === "mobile") vi.stubEnv("MODE", "mobile");
  vi.stubGlobal(
    "navigator",
    Object.create(window.navigator, {
      platform: { value: device },
      maxTouchPoints: { value: 5 },
    }),
  );
  useWorkingFolder.getState().set("/work/hylla/app");
  const d = desktop(
    {
      [INK_AVAILABLE]: () => true,
      [INK_WRITE]: write,
      [INK_READ]: read,
      [INK_DISCARD]: () => null,
      [SETTING]: setting,
      hylla_link_candidates: () => ({
        mode: "card",
        items: [],
        start: 0,
        total: 0,
      }),
    },
    { events: true },
  );
  answerAttachments(new FakeAttachments("/work/hylla", true));
  const heard = heardCommands();
  const onSend = vi.fn();
  const held = {
    text: startText,
    links: startLinks,
    picked: startPicked,
    files: [] as SavedAttachment[],
  };
  // What a caller does from outside the box: a send it holds and then lands,
  // a draft it restores, and a card that closes under it.
  const host = {
    setText: (_: string): void => {},
    setSending: (_: boolean): void => {},
    setClosed: (_: boolean): void => {},
  };
  function Host() {
    const [text, setText] = useState(startText);
    const [sending, setSending] = useState(false);
    const [closed, setClosed] = useState(startClosed);
    const [files, setFiles] = useState<SavedAttachment[]>([]);
    const [links, setLinks] = useState<LinkRequest[]>(startLinks);
    const [picked, setPicked] = useState<string[]>(startPicked);
    held.text = text;
    held.links = links;
    held.picked = picked;
    held.files = files;
    host.setText = setText;
    host.setSending = setSending;
    host.setClosed = setClosed;
    return (
      <>
        {withBar && <KeyboardBar />}
        <Composer
          client={d.client}
          testId="composer"
          label="Comment"
          recipients={{
            picked,
            choices: ["lead", "planner"],
            onChange: setPicked,
          }}
          linking={{ links, setLinks }}
          text={text}
          setText={setText}
          files={files}
          setFiles={setFiles}
          filesLabel="Files to send"
          filesTestId="composer-files"
          withoutFiles={withoutFiles}
          sending={sending}
          sendable={!emptyHoldsSend || text.trim() !== ""}
          sendLabel="Send"
          onSend={onSend}
          previewOf="your comment"
          previewUnder={3}
          maxLines={6}
          closed={closed}
        />
      </>
    );
  }
  const view = render(
    strict ? (
      <StrictMode>
        <Host />
      </StrictMode>
    ) : (
      <Host />
    ),
  );
  const reopen = (): void => {
    view.unmount();
    render(<Host />);
  };
  return {
    d,
    onSend,
    held,
    host,
    heard,
    reopen,
    unmount: () => view.unmount(),
  };
}

function theBox(): HTMLTextAreaElement {
  return screen.getByRole("textbox", {
    name: "Comment",
  }) as HTMLTextAreaElement;
}

const sendButton = () => screen.getByRole("button", { name: "Send" });

/** Send stays pressable while held, so it is its state that says so. */
const sendHeld = () => sendButton().getAttribute("aria-disabled") === "true";

const pen = () => screen.findByRole("button", { name: /write by hand/i });

const noPen = () => screen.queryByRole("button", { name: /write by hand/i });

const mentionList = () =>
  screen.queryByRole("listbox", { name: "Who to mention" });

const linkInput = () => screen.queryByRole("combobox", { name: "Link to" });

/** The person makes a selection in the box, as a keyboard or finger does. */
function choose(box: HTMLTextAreaElement, from: number, to: number): void {
  box.focus();
  box.setSelectionRange(from, to);
  fireEvent.select(box);
}

/** Types `chars` one key at a time at the end of `box`, as a keyboard does. */
function typeKeys(box: HTMLTextAreaElement, chars: string): void {
  for (const ch of chars) {
    box.focus();
    fireEvent.change(box, { target: { value: box.value + ch } });
  }
}

/** The name picked from the @ list by the real path, so its pick leaves To. */
function pickPlanner(box: HTMLTextAreaElement): void {
  typeKeys(box, "Ask @plan");
  fireEvent.keyDown(box, { key: "Enter" });
  expect(box.value).toBe("Ask @planner ");
}

/** Focus leaves the box and takes its selection along, with no select event. */
function loseSelection(box: HTMLTextAreaElement): void {
  box.blur();
  box.setSelectionRange(0, 0);
}

/**
 * WebKit's likely order: the selection collapses, and is reported, while the
 * box still has focus, and only then does focus go. A tracker that listens
 * while focused overwrites what the person chose.
 */
function collapseThenBlur(box: HTMLTextAreaElement): void {
  box.setSelectionRange(0, 0);
  fireEvent.select(box);
  box.blur();
}

/**
 * A finger on the pen. The press's default takes the selection and focus off
 * the box, so a control that keeps them by refusing that default is no worse
 * for it than one that saves the range first.
 */
function pressTakingTheSelection(
  button: HTMLElement,
  box: HTMLTextAreaElement,
): void {
  fireEvent.pointerDown(button, { pointerType: "touch", isPrimary: true });
  if (fireEvent.mouseDown(button)) collapseThenBlur(box);
  fireEvent.pointerUp(button, { pointerType: "touch", isPrimary: true });
  fireEvent.mouseUp(button);
  fireEvent.click(button);
}

/** A finger's tap as iOS WebKit delivers it to the bar's keys: no click. */
function tapNoClick(el: HTMLElement): void {
  const touch = { pointerType: "touch", isPrimary: true, pointerId: 7 };
  const at = { clientX: 30, clientY: 30 };
  fireEvent.pointerDown(el, { ...touch, ...at });
  fireEvent.touchStart(el, { touches: [at], changedTouches: [at] });
  fireEvent.pointerUp(el, { ...touch, ...at });
  fireEvent.touchEnd(el, { touches: [], changedTouches: [at] });
}

/**
 * WebKit's own insert: one typed edit that reaches the box's input handler,
 * as jsdom's missing `execCommand` never lets a Composer test see. Like the
 * real one it acts only where focus is. Returned so a test can hold the build
 * to the one edit that one Undo takes back.
 */
function webKitInsert(box: HTMLTextAreaElement) {
  const typed = vi.fn((cmd: string, _ui: boolean, value?: string): boolean => {
    if (cmd !== "insertText" || value === undefined) return false;
    if (document.activeElement !== box) return false;
    box.setRangeText(value, box.selectionStart, box.selectionEnd, "end");
    box.dispatchEvent(new Event("input", { bubbles: true }));
    return true;
  });
  document.execCommand = typed as unknown as typeof document.execCommand;
  return typed;
}

/**
 * Lets every answer and what follows it finish, for a test that must see the
 * end of something with no change on the page to wait for.
 */
async function settle(): Promise<void> {
  await act(async () => {
    for (let round = 0; round < 3; round++) {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
  });
}

/**
 * A send carrying `paths` has landed. The box never learns of a landing, so
 * the test reports it as the box's host does.
 */
async function landed(paths: readonly string[]): Promise<void> {
  await act(async () => {
    await sentWithInk(paths);
  });
}

/**
 * Goes as far as a person can before the setting is needed: it may be read
 * when the box opens or at the press, and either way the refusal must show.
 */
async function reachTheSetting(): Promise<void> {
  await waitFor(() => {
    if (screen.queryByRole("alert") === null && noPen() === null) {
      throw new Error("neither the pen nor a refusal has appeared");
    }
  });
  const button = noPen();
  if (screen.queryByRole("alert") === null && button !== null) {
    fireEvent.click(button);
  }
}

/** Presses the pen if one is offered; a state may rightly hide it. */
async function pressIfOffered(): Promise<void> {
  const button = noPen();
  if (button !== null) fireEvent.click(button);
  await settle();
}

/**
 * No ruling says which of landing, waiting or refusing each state owes, only
 * what none may do: a pad that was opened ends in one landing or a word to the
 * person, and one never opened has lost nothing.
 */
function neverLostNeverTwice(
  d: ReturnType<typeof open>["d"],
  held: ReturnType<typeof open>["held"],
): void {
  const landed = held.text.split(WORDS).length - 1;
  const pads = d.calls(INK_WRITE).length;
  expect(pads).toBeLessThanOrEqual(1);
  expect(landed).toBeLessThanOrEqual(pads);
  if (pads === 1 && landed === 0) {
    expect(screen.queryByRole("alert")).not.toBeNull();
  }
}

describe("handwriting in the real Composer", () => {
  it("replaces the selection with editable text without sending", async () => {
    const { d, onSend, held } = open();
    const box = theBox();
    choose(box, 7, 15);
    const button = await pen();
    expect(button.getAttribute("data-ability")).toBe("handwriting");
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
    expect(box.selectionStart).toBe(14);
    expect(box.selectionEnd).toBe(14);
    expect(box.readOnly).toBe(false);
    expect(onSend).not.toHaveBeenCalled();
    expect(d.calls(INK_WRITE)).toHaveLength(1);
  });

  // DL-692 item 1: an ability any host may offer, never a card feature, so a
  // private button with the same name and attribute must not pass.
  it("reaches the ink through the one ability and its target contract", async () => {
    const asked = vi.spyOn(handwriting, "available");
    const ran = vi.spyOn(handwriting, "run");
    const { d } = open();
    const box = theBox();
    choose(box, 7, 15);
    fireEvent.click(await pen());
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(asked).toHaveBeenCalled();
    expect(ran).toHaveBeenCalledTimes(1);
    const [target, options] = ran.mock.calls[0];
    expect(options).toEqual({ keepInk: false, takesFiles: true });
    expect(d.calls(INK_WRITE)).toEqual([{ keepInk: false, takesFiles: true }]);
    expect(typeof target.addFile).toBe("function");
    act(() => target.insert(" more"));
    expect(box.value).toBe("Before written more after");
  });

  it("replaces the selection saved before focus moved off the box", async () => {
    const { held } = open();
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    loseSelection(box);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
    expect(box.selectionStart).toBe(14);
    expect(box.selectionEnd).toBe(14);
  });

  it("replaces the selection though the press itself took it away", async () => {
    const { held } = open();
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    pressTakingTheSelection(button, box);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
  });

  it("replaces the selection though the native sheet took it away", async () => {
    const { held } = open({
      write: () => {
        collapseThenBlur(theBox());
        return { text: "written" };
      },
    });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
  });

  it("lands once, as one typed edit, when WebKit's edit also reaches the box", async () => {
    const { held } = open();
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    const typed = webKitInsert(box);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
    expect(typed.mock.calls).toEqual([["insertText", false, "written"]]);
  });

  // By now the pad has dropped the ink, so an edit that says it worked and did
  // nothing would lose the words with nothing said.
  it("lands once when WebKit's edit says it worked and changed nothing", async () => {
    const { held } = open();
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    const saysItWorked = vi.fn(() => true);
    document.execCommand =
      saysItWorked as unknown as typeof document.execCommand;
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(saysItWorked).toHaveBeenCalled();
    expect(held.text).toBe("Before written after");
  });

  // The cleanup StrictMode replays must not leave the box reading as gone.
  it("under StrictMode lands in the live box, never in the shell", async () => {
    const { held } = open({
      strict: true,
      setting: () => ({ keep_ink: true }),
      write: () => ({ text: WORDS, inkPath: "/data/ink/ink-1.png" }),
    });
    render(<LeftInkAlerts />);
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe(`Before ${WORDS} after`));
    expect(held.text).toBe(`Before ${WORDS} after`);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Your picture is not attached");
    expect(screen.queryByTestId("ink-left")).toBeNull();
    expect(useLeftInk.getState().left).toEqual([]);
  });

  // Whether the box may take focus back after a sheet is open on the device:
  // iOS raises no keyboard for focus given outside a press. So the edit is
  // required exactly where the build gave focus back.
  it("lands once when the sheet took focus and WebKit's edit is there", async () => {
    const { held } = open({
      write: () => {
        collapseThenBlur(theBox());
        return { text: "written" };
      },
    });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    const typed = webKitInsert(box);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
    expect(typed.mock.results.filter((r) => r.value === true).length).toBe(
      document.activeElement === box ? 1 : 0,
    );
  });

  it("a closed pad changes nothing and says nothing", async () => {
    const { held, d } = open({
      write: () => {
        throw { code: "cancelled", message: "The ink pad was closed." };
      },
    });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(d.calls(INK_WRITE)).toHaveLength(1));
    await settle();
    expect(box.value).toBe("Before selected after");
    expect(held.text).toBe("Before selected after");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("text landed with focus off the box", () => {
  // `setRangeText` passes React's record of the value. Landed in an empty box
  // with no change heard, clearing the box returns to the recorded value and
  // React stays silent: Send would send words the box no longer shows.
  it("is still heard when the person selects all of it and deletes it", async () => {
    const { held, onSend } = open({ text: "", emptyHoldsSend: true });
    const box = theBox();
    const button = await pen();
    expect(sendHeld()).toBe(true);
    // Refuses where focus is not, as WebKit's does, so a build may try it first.
    webKitInsert(box);
    expect(document.activeElement).not.toBe(box);
    fireEvent.click(button);
    await waitFor(() => expect(held.text).toBe("written"));
    expect(box.value).toBe("written");
    expect(sendHeld()).toBe(false);

    choose(box, 0, box.value.length);
    fireEvent.change(box, { target: { value: "" } });
    expect(box.value).toBe("");
    expect(held.text).toBe("");
    expect(sendHeld()).toBe(true);
    fireEvent.click(sendButton());
    expect(onSend).not.toHaveBeenCalled();
  });
});

describe("a range saved before the text changed", () => {
  it.each([
    {
      how: "typing over it",
      change: (box: HTMLTextAreaElement) => {
        fireEvent.change(box, { target: { value: "Before X after" } });
        box.setSelectionRange(8, 8);
      },
    },
    {
      how: "a mention picked after it",
      change: (box: HTMLTextAreaElement) => {
        box.setSelectionRange(box.value.length, box.value.length);
        typeKeys(box, " @plan");
        fireEvent.keyDown(box, { key: "Enter" });
        expect(box.value).toBe("Before selected after @planner ");
      },
    },
    {
      how: "a send that clears the box",
      change: (
        _: HTMLTextAreaElement,
        host: ReturnType<typeof open>["host"],
      ) => {
        act(() => host.setSending(true));
        act(() => {
          host.setSending(false);
          host.setText("");
        });
      },
    },
    {
      how: "a draft restored once focus had gone",
      change: (
        box: HTMLTextAreaElement,
        host: ReturnType<typeof open>["host"],
      ) => {
        box.blur();
        act(() => host.setText("A draft that came back whole"));
      },
    },
  ])("is not used after $how", async ({ change }) => {
    const { held, host } = open();
    const box = theBox();
    await pen();
    choose(box, 7, 15);
    change(box, host);
    // Read here, not written out: where a value set by a page leaves the
    // caret differs by engine, and only the old offsets are wrong.
    const landed =
      box.value.slice(0, box.selectionStart) +
      "written" +
      box.value.slice(box.selectionEnd);
    fireEvent.click(await pen());
    await waitFor(() => expect(box.value).toBe(landed));
    expect(viewMentions(held.text, held.links).shown).toBe(landed);
  });
});

describe("mentions around converted text", () => {
  it.each([
    {
      where: "before the selection",
      text: "[@planner](./ref/r1) one two",
      pick: "two",
      shown: "@planner one written",
      stored: "[@planner](./ref/r1) one written",
    },
    {
      where: "after the selection",
      text: "one [@planner](./ref/r1) two",
      pick: "one",
      shown: "written @planner two",
      stored: "written [@planner](./ref/r1) two",
    },
  ])("a mention $where stays a mention", async ({
    text,
    pick,
    shown,
    stored,
  }) => {
    const { held } = open({
      text,
      links: [PLANNER],
      picked: ["lead", "planner"],
    });
    const box = theBox();
    const button = await pen();
    const at = box.value.indexOf(pick);
    choose(box, at, at + pick.length);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe(shown));
    expect(held.text).toBe(stored);
    expect(held.links).toEqual([PLANNER]);
    expect(held.picked).toEqual(["lead", "planner"]);
  });

  // DL-681 decides what typing over a mention does, so typing is the oracle:
  // its result is read from a real typed edit, never written out here.
  it.each([
    { where: "cutting into a mention", from: 5, to: 9, ended: true },
    { where: "wholly over a mention", from: 4, to: 12, ended: true },
    { where: "across a mention's start", from: 2, to: 7, ended: true },
    { where: "a caret at a mention's end", from: 12, to: 12, ended: false },
  ])("a selection $where ends as typing there does", async ({
    from,
    to,
    ended,
  }) => {
    const typed = open({ text: "" });
    const typedBox = theBox();
    pickPlanner(typedBox);
    choose(typedBox, from, to);
    fireEvent.change(typedBox, {
      target: {
        value: `${typedBox.value.slice(0, from)}written${typedBox.value.slice(to)}`,
      },
    });
    const byTyping = {
      shown: typedBox.value,
      text: typed.held.text,
      links: typed.held.links,
      picked: typed.held.picked,
    };
    expect(byTyping.picked).toEqual(ended ? ["lead"] : ["lead", "planner"]);
    cleanup();

    const { held } = open({ text: "" });
    const box = theBox();
    await pen();
    pickPlanner(box);
    choose(box, from, to);
    // The pen leaves the row while the @ list is open, so it is found again.
    fireEvent.click(await pen());
    await waitFor(() => expect(box.value).toBe(byTyping.shown));
    expect({
      shown: box.value,
      text: held.text,
      links: held.links,
      picked: held.picked,
    }).toEqual(byTyping);
  });
});

describe("converted text is only text", () => {
  it("makes no recipient and no link from names written by hand", async () => {
    const words = "@planner look at [[this";
    const { held } = open({
      text: "",
      write: () => ({ text: words }),
    });
    const box = theBox();
    const button = await pen();
    box.focus();
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe(words));
    expect(held.text).toBe(words);
    expect(held.picked).toEqual(["lead"]);
    expect(held.links).toEqual([]);
    expect(mentionList()).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull();
  });

  // The box reads a held link's own syntax out of the stored text, so words
  // that spell it could become a mention, or take the place of a real one.
  it.each([
    {
      why: "a held mention gone from the box",
      text: "",
      links: [PLANNER],
      picked: ["lead"],
      pick: "",
      words: "[@planner](./ref/r1)",
      shown: "[@planner](./ref/r1)",
      linkedAt: [] as number[],
    },
    {
      why: "a held mention still in the box after them",
      text: "one [@planner](./ref/r1)",
      links: [PLANNER],
      picked: ["lead", "planner"],
      pick: "one",
      words: "[@planner](./ref/r1)",
      shown: "[@planner](./ref/r1) @planner",
      linkedAt: [21],
    },
    {
      why: "a held [[ link gone from the box",
      text: "",
      links: [CARD_LINK],
      picked: ["lead"],
      pick: "",
      words: "[see this](./ref/r2)",
      shown: "[see this](./ref/r2)",
      linkedAt: [] as number[],
    },
  ])("words spelling the box's link syntax stay words, with $why", async ({
    text,
    links,
    picked,
    pick,
    words,
    shown,
    linkedAt,
  }) => {
    const { held } = open({
      text,
      links,
      picked,
      write: () => ({ text: words }),
    });
    const box = theBox();
    const button = await pen();
    const at = box.value.indexOf(pick);
    choose(box, at, at + pick.length);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe(shown));
    const view = viewMentions(held.text, held.links);
    expect(view.shown).toBe(shown);
    expect(view.spans.map((s) => s.shownAt)).toEqual(linkedAt);
    expect(linksInText(held.text, held.links)).toHaveLength(linkedAt.length);
    expect(held.picked).toEqual(picked);
    expect(mentionList()).toBeNull();
    expect(linkInput()).toBeNull();
  });

  it.each([
    { start: "", written: "@", opens: "the @ list" },
    { start: "[", written: "[", opens: "the [[ picker" },
  ])("a typed edit of $written after '$start' never opens $opens", async ({
    start,
    written,
  }) => {
    const { held } = open({ text: start, write: () => ({ text: written }) });
    const box = theBox();
    const button = await pen();
    choose(box, start.length, start.length);
    const typed = webKitInsert(box);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe(`${start}${written}`));
    expect(typed.mock.calls).toEqual([["insertText", false, written]]);
    expect(held.text).toBe(`${start}${written}`);
    expect(held.picked).toEqual(["lead"]);
    expect(held.links).toEqual([]);
    expect(mentionList()).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull();
  });
});

describe("the pen pressed while the box is doing something else", () => {
  it("while previewing", async () => {
    const { d, held, onSend } = open({
      withBar: true,
      write: () => ({ text: WORDS }),
    });
    const box = theBox();
    await pen();
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "Some words" } });
    const bar = screen.getByRole("toolbar", { name: "Keyboard keys" });
    tapNoClick(within(bar).getByRole("button", { name: "Preview" }));
    expect(
      screen.queryByRole("region", { name: "Preview of your comment" }),
    ).not.toBeNull();
    await pressIfOffered();
    neverLostNeverTwice(d, held);
    expect(held.text).toContain("Some words");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("while a send holds the box", async () => {
    const { d, held, host } = open({ write: () => ({ text: WORDS }) });
    const box = theBox();
    await pen();
    choose(box, 7, 15);
    act(() => host.setSending(true));
    await pressIfOffered();
    neverLostNeverTwice(d, held);
    act(() => host.setSending(false));
    await settle();
    neverLostNeverTwice(d, held);
  });

  // The box takes no edit while a send holds it, and a send that lands empties
  // it, so text returning in that window is the likeliest to go unseen.
  it.each([
    { path: "a plain edit", typedEdit: false },
    { path: "WebKit's typed edit", typedEdit: true },
  ])("text returning during a send, by $path", async ({ typedEdit }) => {
    let answer: (written: { text: string }) => void = () => {};
    const { d, held, host } = open({
      write: () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    if (typedEdit) webKitInsert(box);
    fireEvent.click(button);
    await waitFor(() => expect(d.calls(INK_WRITE)).toHaveLength(1));
    act(() => host.setSending(true));
    await act(async () => {
      answer({ text: WORDS });
    });
    await settle();
    neverLostNeverTwice(d, held);
    act(() => {
      host.setSending(false);
      host.setText("");
    });
    await settle();
    neverLostNeverTwice(d, held);
  });

  it("with the @ list open", async () => {
    const { d, held } = open({ text: "", write: () => ({ text: WORDS }) });
    const box = theBox();
    await pen();
    typeKeys(box, "Ask @plan");
    expect(mentionList()).not.toBeNull();
    await pressIfOffered();
    neverLostNeverTwice(d, held);
    if (mentionList() !== null) fireEvent.keyDown(box, { key: "Enter" });
    await settle();
    neverLostNeverTwice(d, held);
  });

  it("with the [[ picker open", async () => {
    // cmdk keeps the chosen row in sight and sizes its list by observer; jsdom
    // lays nothing out and has neither.
    Element.prototype.scrollIntoView = () => {};
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
      },
    );
    const { d, held } = open({ text: "", write: () => ({ text: WORDS }) });
    const box = theBox();
    await pen();
    typeKeys(box, "See [[");
    await screen.findByRole("combobox", { name: "Link to" });
    await pressIfOffered();
    neverLostNeverTwice(d, held);
    const input = linkInput();
    if (input !== null) fireEvent.keyDown(input, { key: "Escape" });
    await settle();
    neverLostNeverTwice(d, held);
  });
});

describe("a box gone while the pad is open", () => {
  // The pad has dropped the ink by now, so the shell holds the only copy.
  it("leaves the words to copy in the shell and says the picture is not attached", async () => {
    let answer: (written: { text: string; inkPath: string }) => void = () => {};
    const { d, unmount } = open({
      setting: () => ({ keep_ink: true }),
      write: () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    });
    render(<LeftInkAlerts />);
    fireEvent.click(await pen());
    await waitFor(() => expect(d.calls(INK_WRITE)).toHaveLength(1));
    expect(screen.queryByTestId("ink-left")).toBeNull();

    unmount();
    await act(async () => {
      answer({ text: WORDS, inkPath: "/data/ink/ink-1.png" });
    });

    const left = await screen.findByTestId("ink-left");
    const words = within(left).getByRole("textbox", {
      name: "Your handwriting",
    }) as HTMLTextAreaElement;
    expect(words.value).toBe(WORDS);
    expect(left.textContent).toContain("The box for your handwriting has gone");
    expect(left.textContent).toContain("Your kept picture is not attached.");
    expect(within(left).getAllByRole("alert")).toHaveLength(2);
  });

  // A person with no picture told of one would go looking for what never was.
  it("says nothing of a picture when the run returned only words", async () => {
    const pad = padLeftOpen();
    const { d, unmount } = open({ write: pad.write });
    render(<LeftInkAlerts />);
    fireEvent.click(await pen());
    await waitFor(() => expect(d.calls(INK_WRITE)).toHaveLength(1));

    unmount();
    await act(async () => {
      pad.end({ text: WORDS });
    });

    const left = await screen.findByTestId("ink-left");
    const words = within(left).getByRole("textbox", {
      name: "Your handwriting",
    }) as HTMLTextAreaElement;
    expect(words.value).toBe(WORDS);
    expect(left.textContent).not.toMatch(/picture/i);
    expect(within(left).getAllByRole("alert")).toHaveLength(1);
  });
});

describe("a box gone while a send holds its words", () => {
  /** The pad ended during a send, so what it returned is held, in sight. */
  async function heldBySend(written: { text: string; inkPath?: string }) {
    const pad = padLeftOpen();
    const opened = open({
      write: pad.write,
      setting: () => ({ keep_ink: written.inkPath !== undefined }),
    });
    render(<LeftInkAlerts />);
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(opened.d.calls(INK_WRITE)).toHaveLength(1));
    act(() => opened.host.setSending(true));
    await act(async () => {
      pad.end(written);
    });
    await screen.findByTestId("ink-held");
    expect(screen.queryByTestId("ink-left")).toBeNull();
    return opened;
  }

  // Only the Composer holds them now, and the pad has dropped the ink.
  it("hands the words to the shell, once", async () => {
    const { unmount } = await heldBySend({ text: WORDS });
    unmount();
    const left = await screen.findByTestId("ink-left");
    const words = within(left).getByRole("textbox", {
      name: "Your handwriting",
    }) as HTMLTextAreaElement;
    expect(words.value).toBe(WORDS);
    expect(left.textContent).not.toMatch(/picture/i);
    expect(useLeftInk.getState().left).toHaveLength(1);
  });

  it("tells the shell of the kept picture too", async () => {
    const { unmount } = await heldBySend({
      text: WORDS,
      inkPath: "/data/ink/ink-1.png",
    });
    unmount();
    const left = await screen.findByTestId("ink-left");
    const words = within(left).getByRole("textbox", {
      name: "Your handwriting",
    }) as HTMLTextAreaElement;
    expect(words.value).toBe(WORDS);
    expect(left.textContent).toMatch(/picture is not attached/);
    expect(within(left).getAllByText(/picture is not attached/)).toHaveLength(
      1,
    );
  });

  // The send over, the words wait a moment to land. The box going in that
  // moment must not take them.
  it("hands the words to the shell, once, when the send ends and the box goes before they land", async () => {
    const { host, unmount } = await heldBySend({ text: WORDS });
    act(() => host.setSending(false));
    unmount();
    await settle();
    const left = await screen.findByTestId("ink-left");
    const words = within(left).getByRole("textbox", {
      name: "Your handwriting",
    }) as HTMLTextAreaElement;
    expect(words.value).toBe(WORDS);
    expect(useLeftInk.getState().left).toHaveLength(1);
  });
});

describe("the declared start of the keep switch", () => {
  it.each([
    true,
    false,
  ])("input.handwriting keep_ink %s starts the pad's switch there", async (keep) => {
    const { d } = open({ setting: () => ({ keep_ink: keep }) });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(d.calls(INK_WRITE)).toEqual([{ keepInk: keep, takesFiles: true }]);
    expect(d.calls(SETTING).length).toBeGreaterThan(0);
  });

  // The setting says only where a keep switch starts: a box with no keep to
  // offer has no switch, so a missing setting must not stop plain writing.
  it("a box that takes no files asks for no keep, reads no setting and still writes", async () => {
    const { d, held } = open({
      withoutFiles: true,
      setting: () => {
        throw "settings declare no `input.handwriting`";
      },
    });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(held.text).toBe("Before written after");
    expect(d.calls(INK_WRITE)).toEqual([{ keepInk: false, takesFiles: false }]);
    expect(d.calls(SETTING)).toEqual([]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([
    {
      why: "the desktop says it is absent",
      setting: () => {
        throw "settings declare no `input.handwriting`";
      },
    },
    {
      why: "the desktop says its row does not read",
      setting: () => {
        throw "settings `input.handwriting`: invalid type: string, expected a boolean";
      },
    },
    { why: "the answer is empty", setting: () => null },
    {
      why: "the answer holds another type",
      setting: () => ({ keep_ink: "false" }),
    },
  ])("draws an alert and opens no pad when $why", async ({ setting }) => {
    const { d, onSend, held } = open({ setting });
    await reachTheSetting();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("input.handwriting");
    // A pen left live here would open the pad at a default the ruling forbids.
    await pressIfOffered();
    expect(d.calls(INK_WRITE)).toEqual([]);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "input.handwriting",
    );
    expect(held.text).toBe("Before selected after");
    expect(onSend).not.toHaveBeenCalled();
  });

  // A read that failed once is not a verdict for the life of the box. A build
  // that reads when the box opens is read again by opening it again.
  it.each([
    {
      why: "a refused read",
      bad: () => {
        throw "settings declare no `input.handwriting`";
      },
    },
    { why: "an unreadable answer", bad: () => ({ keep_ink: "true" }) },
  ])("reads again after $why, and the alert clears on a good read", async ({
    bad,
  }) => {
    let declared = false;
    const { d, reopen } = open({
      setting: () => (declared ? { keep_ink: true } : bad()),
    });
    await reachTheSetting();
    await screen.findByRole("alert");
    const reads = d.calls(SETTING).length;
    declared = true;
    if (noPen() === null) reopen();
    const again = await pen();
    choose(theBox(), 7, 15);
    fireEvent.click(again);
    await waitFor(() => expect(theBox().value).toBe("Before written after"));
    expect(d.calls(SETTING).length).toBeGreaterThan(reads);
    expect(d.calls(INK_WRITE)).toEqual([{ keepInk: true, takesFiles: true }]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  /** The pen pressed with keeping on, and the kept picture back in the box. */
  async function landKeptPicture(
    withoutFiles: boolean,
    more: Pick<Opening, "read"> = {},
  ) {
    const opened = open({
      withoutFiles,
      setting: () => ({ keep_ink: true }),
      // A native answer may bring a picture even to a box that asked for no
      // keep, and the box must still say what became of it.
      write: () => ({ text: "written", inkPath: INK_PATH }),
      ...more,
    });
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    await settle();
    expect(opened.d.calls(INK_WRITE)).toEqual([
      withoutFiles
        ? { keepInk: false, takesFiles: false }
        : { keepInk: true, takesFiles: true },
    ]);
    return opened;
  }

  // Going without the picture must be the person's own choice, never a loss
  // they were not told of; the read failing is no reason to give up on it.
  it("a kept picture that could not be read holds Send, says why, and Try again reads it again", async () => {
    let reads = 0;
    const { d, held, onSend } = await landKeptPicture(false, {
      read: () => {
        reads += 1;
        if (reads === 1) throw READ_REFUSED;
        return PNG.slice().buffer;
      },
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Your picture is not attached");
    expect(alert.textContent).toContain(READ_REFUSED.message);
    expect(alert.textContent).not.toContain(
      "Hylla cannot attach kept handwriting yet.",
    );
    expect(held.files).toEqual([]);
    expect(sendHeld()).toBe(true);
    expect(screen.getByTestId("composer-held").textContent).toBe(
      PICTURE_HOLDS_SEND,
    );
    fireEvent.click(sendButton());
    expect(onSend).not.toHaveBeenCalled();
    expect(useLeftInk.getState().left).toEqual([]);
    expect(
      within(alert).getByRole("button", { name: "Drop the picture" }),
    ).toBeTruthy();
    tapNoClick(within(alert).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(held.files).toHaveLength(1));
    expect(reads).toBe(2);
    await waitFor(() => expect(sendHeld()).toBe(false));
    expect(screen.queryByRole("alert")).toBeNull();
    await settle();
    expect(d.calls(INK_DISCARD)).toEqual([]);
    await landed(held.files.map((f) => f.path));
    expect(d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });

  // The whole point of keeping the picture: it goes with the words, and nothing
  // is left for the person to decide. The iPad's copy goes only once the desktop
  // holds the same bytes and a send carrying them has landed.
  it("a kept picture on a host that takes files is one file waiting to go, with no alert", async () => {
    const { d, held, heard, onSend } = await landKeptPicture(false, {
      read: () => PNG.slice().buffer,
    });
    await waitFor(() => expect(held.files).toHaveLength(1));
    expect(held.files[0].media_type).toBe("image/png");
    expect(held.files[0].size).toBe(PNG.byteLength);
    expect(d.calls(INK_READ)).toEqual([{ path: INK_PATH }]);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("composer-held")).toBeNull();
    await waitFor(() => expect(sendHeld()).toBe(false));
    expect(useLeftInk.getState().left).toEqual([]);
    expect((await pen()).getAttribute("aria-disabled")).toBeNull();
    fireEvent.click(sendButton());
    expect(onSend).toHaveBeenCalledTimes(1);
    await settle();
    expect(d.calls(INK_DISCARD)).toEqual([]);
    await landed(held.files.map((f) => f.path));
    expect(d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
    expect(heard.indexOf("hylla_attachment_save")).toBeGreaterThan(-1);
    expect(heard.indexOf("hylla_attachment_save")).toBeLessThan(
      heard.indexOf(INK_DISCARD),
    );
    expect(useLeftInk.getState().left).toEqual([]);
  });

  it("dropping the kept picture releases Send and keeps the text", async () => {
    const { held, onSend } = await landKeptPicture(false);
    expect(sendHeld()).toBe(true);
    tapNoClick(screen.getByRole("button", { name: "Drop the picture" }));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("composer-held")).toBeNull();
    expect(sendHeld()).toBe(false);
    expect(held.text).toBe("Before written after");
    expect(onSend).not.toHaveBeenCalled();
    fireEvent.click(sendButton());
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  // The alert promises the picture stays on this iPad, so Drop may only let
  // Send go without it. The ink plugin is the one place a delete could go.
  it("dropping the kept picture asks the device for nothing", async () => {
    const { heard } = await landKeptPicture(false);
    const beforeDrop = heard.length;
    tapNoClick(screen.getByRole("button", { name: "Drop the picture" }));
    await settle();
    expect(
      heard
        .slice(beforeDrop)
        .filter(
          (c) => c.startsWith("plugin:") && !c.startsWith("plugin:event|"),
        ),
    ).toEqual([]);
    // The picture was read to try to attach it, before any Drop.
    expect(
      heard.filter(
        (c) => c.startsWith("plugin:hylla-markup|") && c !== INK_AVAILABLE,
      ),
    ).toEqual([INK_WRITE, INK_READ]);
  });

  // Survives however the check above is worded: the delete is the one thing
  // Drop must never cause, on a picture the alert says stays on this iPad.
  it("a refused picture dropped is never deleted, then or later", async () => {
    const { heard } = await landKeptPicture(false);
    tapNoClick(screen.getByRole("button", { name: "Drop the picture" }));
    await settle();
    expect(heard).not.toContain(INK_DISCARD);
  });

  it("a kept picture on a host that takes no files says so and leaves Send free", async () => {
    const { d, held, onSend } = await landKeptPicture(true);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("This box cannot take a picture.");
    expect(held.files).toEqual([]);
    expect(d.calls(INK_READ)).toEqual([]);
    expect(d.calls(INK_DISCARD)).toEqual([]);
    expect(sendHeld()).toBe(false);
    expect(screen.queryByTestId("composer-held")).toBeNull();
    expect(onSend).not.toHaveBeenCalled();
    fireEvent.click(sendButton());
    expect(onSend).toHaveBeenCalledTimes(1);
    // A send does not answer for the picture: only the person's Close does.
    const afterSend = screen.getByRole("alert");
    expect(document.body.contains(afterSend)).toBe(true);
    expect(afterSend.textContent).toContain("This box cannot take a picture.");
    // Here Try again would save a picture the box cannot send.
    expect(
      within(afterSend).queryByRole("button", { name: "Try again" }),
    ).toBeNull();
    tapNoClick(within(afterSend).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // The Composer's own alert is the only word of the picture, and it goes with
  // the box: the person would believe the picture went with the text.
  it.each([
    { host: "takes files", withoutFiles: false },
    { host: "takes no files", withoutFiles: true },
  ])("a kept picture on a host that $host is told in the shell when the box goes", async ({
    withoutFiles,
  }) => {
    const { unmount } = await landKeptPicture(withoutFiles);
    render(<LeftInkAlerts />);
    expect(screen.queryByTestId("ink-left")).toBeNull();
    unmount();
    const left = await screen.findByTestId("ink-left");
    expect(left.textContent).toMatch(/picture is not attached/);
    expect(within(left).getAllByText(/picture is not attached/)).toHaveLength(
      1,
    );
  });

  // What the person ended is not raised again by the box going.
  it.each([
    { press: "Drop the picture", withoutFiles: false },
    { press: "Close", withoutFiles: true },
  ])("a picture the person answered with $press says nothing when the box goes", async ({
    press,
    withoutFiles,
  }) => {
    const { unmount } = await landKeptPicture(withoutFiles);
    render(<LeftInkAlerts />);
    const alert = await screen.findByRole("alert");
    tapNoClick(within(alert).getByRole("button", { name: press }));
    unmount();
    await settle();
    expect(screen.queryByTestId("ink-left")).toBeNull();
    expect(useLeftInk.getState().left).toEqual([]);
  });

  // The box did take files when the picture came back: closing the card does
  // not make it a box that never could.
  it("a card closing under a kept picture does not say the box cannot take one", async () => {
    const { host } = await landKeptPicture(false);
    act(() => host.setClosed(true));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Your picture is not attached");
    expect(alert.textContent).not.toContain("This box cannot take a picture.");
    expect(alert.textContent).not.toContain(
      "Hylla cannot attach kept handwriting yet.",
    );
    // A closed card cannot send, so nothing here speaks of sending.
    expect(alert.textContent).not.toMatch(/\bsend\b/i);
    expect(screen.queryByTestId("composer-held")).toBeNull();
    tapNoClick(within(alert).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // One alert with one Drop answers for one picture, so a second never comes
  // while the first waits, and the pen is back once the person has answered.
  it("a second kept picture never leaves the first forgotten in silence", async () => {
    const { d } = await landKeptPicture(false);
    expect(noPen()).toBeNull();
    expect(d.calls(INK_WRITE)).toHaveLength(1);
    tapNoClick(screen.getByRole("button", { name: "Drop the picture" }));
    expect((await pen()).getAttribute("aria-disabled")).toBeNull();
    expect(d.calls(INK_WRITE)).toHaveLength(1);
  });

  // The pad's switch is the person's last word: with it turned off, nothing was
  // kept, and a word of a picture would send them looking for what never was.
  it("the person turning the switch off on the pad leaves no word of a picture", async () => {
    const { d, unmount } = open({
      setting: () => ({ keep_ink: true }),
      write: () => ({ text: "written" }),
    });
    render(<LeftInkAlerts />);
    const box = theBox();
    const button = await pen();
    choose(box, 7, 15);
    fireEvent.click(button);
    await waitFor(() => expect(box.value).toBe("Before written after"));
    await settle();
    expect(d.calls(INK_WRITE)).toEqual([{ keepInk: true, takesFiles: true }]);
    expect(d.calls(INK_READ)).toEqual([]);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("composer-held")).toBeNull();
    expect(sendHeld()).toBe(false);
    expect(noPen()).not.toBeNull();
    unmount();
    await settle();
    expect(screen.queryByTestId("ink-left")).toBeNull();
    expect(useLeftInk.getState().left).toEqual([]);
  });
});

describe("where the box offers no ink", () => {
  async function offersNothing(d: ReturnType<typeof open>["d"]): Promise<void> {
    // Give a wrongly made availability check every chance to resolve.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(noPen()).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(d.calls(INK_AVAILABLE)).toEqual([]);
    expect(d.calls(INK_WRITE)).toEqual([]);
    expect(d.calls(SETTING)).toEqual([]);
  }

  it("offers no ink entry, native call or setting read on iPhone", async () => {
    const { d } = open({ device: "iPhone" });
    await offersNothing(d);
  });

  it("offers none on the desktop build, whatever the device says", async () => {
    const { d } = open({ build: "desktop" });
    await offersNothing(d);
  });

  it("offers none on a box that can no longer send", async () => {
    const { d } = open({ closed: true });
    await offersNothing(d);
  });
});
