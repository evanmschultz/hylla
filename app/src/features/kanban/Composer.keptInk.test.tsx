// @vitest-environment jsdom

import { createHash } from "node:crypto";
import {
  answerAttachments,
  DEFAULT_MAX_BYTES,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { INK_AVAILABLE, INK_WRITE } from "@/features/ink/handwriting";
import {
  LeftInkAlerts,
  PICTURE_BOX_CLOSED,
  PICTURE_HOLDS_SEND,
  PICTURE_LEFT,
  PICTURE_MAY_BE_THERE,
  PICTURE_NOT_CONFIRMED,
  PICTURE_WAITS,
} from "@/features/ink/InkSays";
import { resetKeptInkForTests, sentWithInk } from "@/features/ink/keptInk";
import {
  freshInkPath,
  later,
  longEnoughToHash,
  onAnIpad,
} from "@/features/ink/keptInk.test-support";
import { useLeftInk } from "@/features/ink/leftInk";
import {
  HyllaClientError,
  type LinkRequest,
  type SavedAttachment,
} from "@/lib/hylla";
import { SAVE_PART_BYTES } from "@/lib/hylla/client";
import { SHIPPED_MAX_FRAME } from "@/lib/remote/frameBound.test-support";
import { useWorkingFolder } from "@/lib/workingFolder";
import {
  FakeDisk,
  type FakeEntry,
} from "@/modules/explorer/fsBoundary.test-support";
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
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import { type Answer, desktop } from "./desktop.test-support";

/**
 * A kept handwriting picture going with the box's words: the real Composer, its
 * real "+", the real client and the real folder browser, with the plugin and
 * the desktop answered at the Tauri boundary.
 */

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
});

// jsdom lays nothing out, so the real virtualizer would mount no rows at all.
vi.mock("@tanstack/react-virtual", () => ({
  defaultRangeExtractor: () => [],
  useVirtualizer: ({ count }: { count: number }) => ({
    getTotalSize: () => count * 24,
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        size: 24,
        start: index * 24,
      })),
    scrollToIndex: () => {},
    measure: () => {},
  }),
}));

beforeAll(async () => {
  // The folder browser is loaded lazily. Its first load is the module's first
  // transform, which under a busy machine outlasts a `findBy` wait.
  await import("@/features/attachments/FolderPicker");
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => {
  cleanup();
  clearMocks();
  useWorkingFolder.getState().set(null);
  useLeftInk.setState({ left: [] });
  resetKeptInkForTests();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const INK_READ = "plugin:hylla-markup|ink_read";
const INK_DISCARD = "plugin:hylla-markup|ink_discard";
const SETTING = "hylla_handwriting_settings";
const INK_PATH = "/data/ink/ink-1.png";
const PNG_HEADER = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const PNG = Uint8Array.from([...PNG_HEADER, 1, 2, 3]);
const MIB = 1024 * 1024;

/** The name a picture is saved under: nothing else tells two pictures apart. */
const HANDWRITING_NAME =
  /^Handwriting \d{4}-\d{2}-\d{2} \d{2}\.\d{2}\.\d{2}\.png$/;

/** The desktop's words when the project a save names has gone from the disk. */
const PROJECT_GONE = {
  error: "That folder is gone, or is not one Hylla can use. Choose a project.",
  choose_project: true,
};

interface SavePart {
  header: {
    upload: string;
    dir: string;
    name: string;
    offset: number;
    total: number;
    send?: string;
  };
  bytes: Uint8Array;
}

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });

/** Answers before whatever is already installed, by `invoke`'s own arguments. */
function inFront(
  answer: (cmd: string, args: unknown, options: unknown) => unknown,
): void {
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown, options?: unknown) => unknown;
      };
    }
  ).__TAURI_INTERNALS__;
  const behind = internals.invoke;
  internals.invoke = async (cmd, args, options) => {
    const answered = await answer(cmd, args, options);
    return answered !== undefined ? answered : behind(cmd, args, options);
  };
}

interface Opening {
  read?: Answer;
  discard?: Answer;
  place?: FakeAttachments;
  folder?: string | null;
  sendKey?: string;
  strict?: boolean;
  /** Runs at each saved part, before the fake sees it: it may wait or refuse. */
  beforeSave?: () => unknown;
  /** Answers each saved part itself, for a file the one-part fake cannot take. */
  savePart?: (part: SavePart) => unknown;
}

/** The real Composer on an iPad, in a host that holds its state as a form does. */
function open({
  read = () => PNG.slice().buffer,
  discard = () => null,
  place = new FakeAttachments("/work/hylla", true, { home: "/work" }),
  folder = "/work/hylla/app",
  sendKey,
  strict = false,
  beforeSave,
  savePart,
}: Opening = {}) {
  onAnIpad();
  useWorkingFolder.getState().set(folder);
  let endPad: (written: { text: string; inkPath?: string }) => void = () => {};
  const d = desktop(
    {
      [INK_AVAILABLE]: () => true,
      [INK_WRITE]: () =>
        new Promise((resolve) => {
          endPad = resolve;
        }),
      [INK_READ]: read,
      [INK_DISCARD]: discard,
      [SETTING]: () => ({ keep_ink: true }),
      hylla_link_candidates: () => ({
        mode: "card",
        items: [],
        start: 0,
        total: 0,
      }),
    },
    { events: true },
  );
  const disk = new FakeDisk({
    "": [dir("work")],
    "/work": [dir("hylla")],
    [place.project]: [dir(".hylla"), dir("src")],
    [`${place.project}/.hylla`]: [],
    [`${place.project}/src`]: [],
  });
  inFront((cmd, args) => disk.handle(cmd, args));
  answerAttachments(place);
  const parts: SavePart[] = [];
  inFront(async (cmd, args, options) => {
    if (cmd !== "hylla_attachment_save") return undefined;
    await beforeSave?.();
    if (savePart === undefined) return undefined;
    const headers = (options as { headers: Record<string, string> }).headers;
    const part = {
      header: JSON.parse(headers["x-hylla-part"]) as SavePart["header"],
      bytes: (args as Uint8Array).slice(),
    };
    parts.push(part);
    return savePart(part);
  });
  // On top of everything, so it hears each command in the order it was asked.
  const heard: string[] = [];
  inFront((cmd) => {
    heard.push(cmd);
    return undefined;
  });
  const onSend = vi.fn();
  const held = { text: "", files: [] as SavedAttachment[] };
  const host = {
    setSending: (_: boolean): void => {},
    setClosed: (_: boolean): void => {},
  };
  function Host() {
    const [text, setText] = useState("");
    const [sending, setSending] = useState(false);
    const [closed, setClosed] = useState(false);
    const [files, setFiles] = useState<SavedAttachment[]>([]);
    const [links, setLinks] = useState<LinkRequest[]>([]);
    const [picked, setPicked] = useState<string[]>(["lead"]);
    held.text = text;
    held.files = files;
    host.setSending = setSending;
    host.setClosed = setClosed;
    return (
      <Composer
        client={d.client}
        testId="composer"
        label="Comment"
        recipients={{ picked, choices: ["lead"], onChange: setPicked }}
        linking={{ links, setLinks }}
        text={text}
        setText={setText}
        files={files}
        setFiles={setFiles}
        filesLabel="Files to send"
        filesTestId="composer-files"
        sending={sending}
        closed={closed}
        sendable
        sendLabel="Send"
        onSend={onSend}
        previewOf="your comment"
        previewUnder={3}
        maxLines={6}
        {...(sendKey !== undefined ? { sendKey } : {})}
      />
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
  return {
    d,
    onSend,
    held,
    host,
    heard,
    place,
    parts,
    unmount: () => view.unmount(),
    endPad: (written: { text: string; inkPath?: string }) => endPad(written),
  };
}

// A chooser open over the box hides it from the accessibility tree, and what
// Send's state says then is still the point. A hidden button has no computed
// name, so a role query by name cannot find it: its label or words name it.
const sendButton = () =>
  screen.getByText(
    (_, el) =>
      el instanceof HTMLButtonElement &&
      (el.getAttribute("aria-label") ?? el.textContent) === "Send",
  );

/** Send stays pressable while held, so it is its state that says so. */
const sendHeld = () => sendButton().getAttribute("aria-disabled") === "true";

const dropButton = () =>
  screen.getByRole("button", { name: "Drop the picture" });

/** A finger's tap as iOS WebKit delivers it to the bar's keys: no click. */
function tapNoClick(el: HTMLElement): void {
  const touch = { pointerType: "touch", isPrimary: true, pointerId: 7 };
  const at = { clientX: 30, clientY: 30 };
  fireEvent.pointerDown(el, { ...touch, ...at });
  fireEvent.touchStart(el, { touches: [at], changedTouches: [at] });
  fireEvent.pointerUp(el, { ...touch, ...at });
  fireEvent.touchEnd(el, { touches: [], changedTouches: [at] });
}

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

/** Every desktop path the box now holds, as its host sends them. */
const filesOf = (opened: ReturnType<typeof open>): string[] =>
  opened.held.files.map((f) => f.path);

/** The pad opened, left open until the test ends it. */
async function padOpen(opened: ReturnType<typeof open>): Promise<void> {
  fireEvent.click(
    await screen.findByRole("button", { name: /write by hand/i }),
  );
  await waitFor(() => expect(opened.d.calls(INK_WRITE)).toHaveLength(1));
}

/** The person pressed Use text with the keep switch on. */
async function backWithPicture(
  opened: ReturnType<typeof open>,
  inkPath: string = INK_PATH,
): Promise<void> {
  await padOpen(opened);
  await act(async () => {
    opened.endPad({ text: "written", inkPath });
  });
  await waitFor(() => expect(opened.held.text).toContain("written"));
}

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

/** The desktop saying a file is whole, with the hash it reports, if any. */
function savedAnswer(header: SavePart["header"], hash?: string) {
  return {
    state: "saved",
    saved: {
      path: `/work/hylla/.hylla/attachments/${header.name}`,
      file_name: header.name,
      size: header.total,
      ...(hash !== undefined ? { sha256: hash } : {}),
      media_type: "image/png",
    },
  };
}

/** Bytes that do not compress, as a dense page of ink nearly does not. */
function incompressible(size: number): Uint8Array {
  const bytes = new Uint8Array(size);
  bytes.set(PNG_HEADER);
  let x = 0x9e3779b9;
  for (let i = PNG_HEADER.length; i < size; i++) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    bytes[i] = x & 0xff;
  }
  return bytes;
}

describe("a kept picture attached to the box", () => {
  it("is saved under its own name, with the same bytes, for this send", async () => {
    const opened = open({ sendKey: "send-1" });
    await backWithPicture(opened);
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    const [file] = opened.held.files;
    expect(file.file_name).toMatch(HANDWRITING_NAME);
    expect(file.path).toBe(`/work/hylla/.hylla/attachments/${file.file_name}`);
    expect(file.sha256).toBe(sha256(PNG));
    expect(file.media_type).toBe("image/png");
    expect(opened.place.parts.map((p) => p.send)).toEqual(["send-1"]);
    expect(opened.place.parts.map((p) => p.dir)).toEqual(["/work/hylla/app"]);
  });

  // The iPad's copy is held only once the desktop confirms the same bytes by
  // hash, so this answer reports the hash of exactly what the pad's file served.
  it("ink_discard is called only after attachmentSave resolved and the send carrying it landed", async () => {
    const saving = later();
    const opened = open({
      beforeSave: () => saving.promise,
      savePart: ({ header }) => savedAnswer(header, sha256(PNG)),
    });
    await backWithPicture(opened);
    await waitFor(() =>
      expect(opened.heard).toContain("hylla_attachment_save"),
    );
    await settle();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await act(async () => {
      saving.resolve();
    });
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    await settle();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });

  it("a refused save leaves the iPad's copy alone and holds Send, and Try again saves it", async () => {
    let refusing = true;
    const opened = open({
      beforeSave: () => {
        if (refusing) throw { error: "The computer's disk is full." };
      },
    });
    await backWithPicture(opened);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Your picture is not attached");
    expect(alert.textContent).toContain("The computer's disk is full.");
    expect(sendHeld()).toBe(true);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    refusing = false;
    tapNoClick(within(alert).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(sendHeld()).toBe(false);
    await settle();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });

  // `mobile/main.tsx` mounts the app this way, and a second run of the landing
  // would save the picture twice.
  it("under StrictMode reads, saves and holds once, and its landing discards once", async () => {
    const opened = open({ strict: true });
    await backWithPicture(opened);
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    await settle();
    expect(opened.d.calls(INK_READ)).toHaveLength(1);
    expect(opened.place.saved).toHaveLength(1);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });
});

// Any doubt keeps the iPad's copy, and a send is never the proof. An answer that
// does not carry the hash of the bytes read here is a refusal: not attached, the
// copy kept, the person told, and Send held until they answer it.
describe("a save that does not confirm the same bytes", () => {
  /** With no save asked, keeping the copy would prove nothing at all. */
  async function refusedAndKept(
    opened: ReturnType<typeof open>,
    says: string | RegExp,
  ): Promise<void> {
    await waitFor(() => expect(opened.parts).toHaveLength(1));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Your picture is not attached");
    expect(alert.textContent).toMatch(says);
    expect(
      within(alert).getByRole("button", { name: "Try again" }),
    ).toBeTruthy();
    expect(
      within(alert).getByRole("button", { name: "Drop the picture" }),
    ).toBeTruthy();
    expect(screen.getByTestId("composer-held").textContent).toBe(
      PICTURE_HOLDS_SEND,
    );
    expect(sendHeld()).toBe(true);
    expect(opened.held.files).toEqual([]);
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    fireEvent.click(sendButton());
    await longEnoughToHash();
    expect(opened.onSend).not.toHaveBeenCalled();
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    // Not attached, so not held: even a send carrying that path lets nothing go.
    await landed([savedAnswer(opened.parts[0].header).saved.path]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  }

  it("the answer carries a different sha256: refused, not attached, the copy kept", async () => {
    const opened = open({
      savePart: ({ header }) => savedAnswer(header, sha256(Uint8Array.of(0))),
    });
    await backWithPicture(opened);
    await refusedAndKept(opened, PICTURE_NOT_CONFIRMED);
  });

  it("the answer carries no sha256: refused, not attached, the copy kept", async () => {
    const opened = open({
      savePart: ({ header }) => savedAnswer(header),
    });
    await backWithPicture(opened);
    await refusedAndKept(opened, /did not give the sha256/);
  });

  // The desktop may well hold the first file, and nothing deletes it. Try again
  // is still the person's way on, so what it may cost is said and nothing more.
  it.each([
    {
      how: "the save timed out",
      firstAnswer: (): never => {
        throw new HyllaClientError(
          "tauri",
          "invoke hylla_attachment_save timed out after 60000ms",
          { timeoutMs: 60_000 },
        );
      },
    },
    {
      how: "the answer's sha256 differs",
      firstAnswer: (answer: { saved: SavedAttachment }) => ({
        ...answer,
        saved: { ...answer.saved, sha256: "0".repeat(64) },
      }),
    },
    {
      how: "the answer has no sha256",
      firstAnswer: (answer: { saved: SavedAttachment }) => {
        const { sha256: _gone, ...saved } = answer.saved;
        return { ...answer, saved };
      },
    },
  ])("after $how, Try again may leave a second file on the desktop, and the alert says only that", async ({
    firstAnswer,
  }) => {
    const place = new FakeAttachments("/work/hylla", true);
    let tries = 0;
    const opened = open({
      place,
      savePart: ({ header, bytes }) => {
        tries += 1;
        const answer = place.save(header, bytes);
        return tries === 1 ? firstAnswer(answer) : answer;
      },
    });
    await backWithPicture(opened);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(PICTURE_MAY_BE_THERE);
    // Whether the desktop holds it is not known, either way.
    expect(alert.textContent).not.toMatch(
      /\b(was|is) saved\b|not saved|saved nothing|no copy/i,
    );
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);

    tapNoClick(within(alert).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    expect(place.saved).toHaveLength(2);
    expect(opened.held.files).toEqual([place.saved[1]]);
    // One picture has one name: the desktop numbers the second copy itself.
    expect(new Set(opened.parts.map((p) => p.header.name)).size).toBe(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(sendHeld()).toBe(false);
    await settle();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    // Only the file the box holds carries the picture; the first copy does not.
    await landed([place.saved[0].path]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });

  // The desktop answered, in its own words, so there is no doubt to speak of.
  it("a save the desktop refused in words says no more than those words", async () => {
    const opened = open({
      beforeSave: () => {
        throw { error: "The computer's disk is full." };
      },
    });
    await backWithPicture(opened);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The computer's disk is full.");
    expect(alert.textContent).not.toContain(PICTURE_MAY_BE_THERE);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  it("a picture that could not be read never reached the computer, and says so by saying nothing of it", async () => {
    const opened = open({
      read: () => {
        throw {
          code: "inkGone",
          message: "The kept picture is gone from this iPad.",
        };
      },
    });
    await backWithPicture(opened);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(
      "The kept picture is gone from this iPad.",
    );
    expect(alert.textContent).not.toContain(PICTURE_MAY_BE_THERE);
    expect(opened.place.parts).toEqual([]);
  });

  // Nothing a closed card holds will ever go, so the iPad's copy is the one to keep.
  it("a card closing while the picture saves adds no file and keeps the copy", async () => {
    const saving = later();
    const opened = open({ beforeSave: () => saving.promise });
    await backWithPicture(opened);
    await waitFor(() =>
      expect(opened.heard).toContain("hylla_attachment_save"),
    );
    act(() => opened.host.setClosed(true));
    await act(async () => {
      saving.resolve();
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(PICTURE_BOX_CLOSED);
    expect(alert.textContent).toContain(PICTURE_MAY_BE_THERE);
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    tapNoClick(within(alert).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("alert")).toBeNull();
    // A discard reaches the plugin only after the answering layers yield.
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    expect(opened.place.saved).toHaveLength(1);
    await landed(opened.place.saved.map((f) => f.path));
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  it("the save never answers: no discard, Send is held, and the person is told", async () => {
    const answer = later();
    const opened = open({ beforeSave: () => answer.promise });
    await backWithPicture(opened);
    await waitFor(() =>
      expect(opened.heard).toContain("hylla_attachment_save"),
    );
    await longEnoughToHash();
    expect(screen.getByTestId("composer-held").textContent).toMatch(/saving/i);
    expect(sendHeld()).toBe(true);
    fireEvent.click(sendButton());
    await longEnoughToHash();
    expect(opened.onSend).not.toHaveBeenCalled();
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    // Ends the client's own deadline, which would outlive this test.
    opened.unmount();
    await act(async () => {
      answer.resolve();
    });
    await settle();
  });
});

// The desktop's copy of a file saved for a send is swept if that send never
// lands, so until a send carrying it has landed the iPad's copy is the only
// one sure to last. The box alone never learns of a landing: only its host
// does, so nothing the box does on its own may let the copy go.
describe("a kept picture attached and not yet sent", () => {
  /** Attached: in the box's files, hashed, past every check of the save. */
  async function attached(opened: ReturnType<typeof open>, inkPath: string) {
    await backWithPicture(opened, inkPath);
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    expect(opened.d.calls(INK_READ)).toEqual([{ path: inkPath }]);
  }

  it("stays on the iPad while the box holds it", async () => {
    const inkPath = freshInkPath("attached");
    const opened = open();
    await attached(opened, inkPath);
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    expect(opened.onSend).not.toHaveBeenCalled();
  });

  // Route A: the box is left unsent, and the desktop later sweeps its copy.
  it("left with the picture attached and unsent, the iPad's copy stays", async () => {
    const inkPath = freshInkPath("left");
    const opened = open();
    await attached(opened, inkPath);
    opened.unmount();
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  // Route D: a closed question sends nothing, so its file is swept unsent.
  it("a card closing after the picture is attached keeps the iPad's copy", async () => {
    const inkPath = freshInkPath("closed");
    const opened = open();
    await attached(opened, inkPath);
    act(() => opened.host.setClosed(true));
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  // Send in the box is only the host's cue: the box cannot know it landed.
  it("Send pressed in the box lets nothing go: only the host knows it landed", async () => {
    const inkPath = freshInkPath("pressed");
    const opened = open();
    await attached(opened, inkPath);
    await waitFor(() => expect(sendHeld()).toBe(false));
    fireEvent.click(sendButton());
    expect(opened.onSend).toHaveBeenCalledTimes(1);
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });
});

describe("while a picture is saving", () => {
  it("holds Send and says so, with no alert, however Send is pressed", async () => {
    const reading = later<ArrayBuffer>();
    const opened = open({ read: () => reading.promise });
    await backWithPicture(opened);
    await waitFor(() => expect(opened.d.calls(INK_READ)).toHaveLength(1));
    expect(sendHeld()).toBe(true);
    expect(screen.getByTestId("composer-held").textContent).toMatch(/saving/i);
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(sendButton());
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Comment" }), {
      key: "Enter",
      ctrlKey: true,
    });
    // The click starts no submit of its own, so the form's route is pressed alone.
    fireEvent.submit(screen.getByTestId("composer"));
    // Last: a lift swallows the click that would follow it.
    tapNoClick(sendButton());
    expect(opened.onSend).not.toHaveBeenCalled();
    await act(async () => {
      reading.resolve(PNG.slice().buffer);
    });
    await waitFor(() => expect(sendHeld()).toBe(false));
    expect(opened.held.files).toHaveLength(1);
    expect(screen.queryByTestId("composer-held")).toBeNull();
  });

  // A person who gave up on the picture must not have it turn up in what they
  // send, or have the iPad's copy go with nothing to show for it.
  it("Drop before the read answers releases Send, and the late answer saves nothing", async () => {
    const reading = later<ArrayBuffer>();
    const opened = open({ read: () => reading.promise });
    await backWithPicture(opened);
    await waitFor(() => expect(opened.d.calls(INK_READ)).toHaveLength(1));
    tapNoClick(dropButton());
    expect(sendHeld()).toBe(false);
    await act(async () => {
      reading.resolve(PNG.slice().buffer);
    });
    await longEnoughToHash();
    expect(opened.place.parts).toEqual([]);
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  it("Drop before the save answers releases Send, and the late answer adds no file and discards nothing", async () => {
    const saving = later();
    const opened = open({ beforeSave: () => saving.promise });
    await backWithPicture(opened);
    await waitFor(() =>
      expect(opened.heard).toContain("hylla_attachment_save"),
    );
    tapNoClick(dropButton());
    expect(sendHeld()).toBe(false);
    await act(async () => {
      saving.resolve();
    });
    await settle();
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    expect(opened.place.saved).toHaveLength(1);
    await landed(opened.place.saved.map((f) => f.path));
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  // The person ended the picture, so its refusal has no one left to answer it.
  it("Drop before a refusal answers releases Send, and the late refusal says nothing", async () => {
    const saving = later();
    const opened = open({
      beforeSave: async () => {
        await saving.promise;
        throw { error: "The computer's disk is full." };
      },
    });
    await backWithPicture(opened);
    await waitFor(() =>
      expect(opened.heard).toContain("hylla_attachment_save"),
    );
    tapNoClick(dropButton());
    expect(sendHeld()).toBe(false);
    await act(async () => {
      saving.resolve();
    });
    await longEnoughToHash();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("composer-held")).toBeNull();
    expect(sendHeld()).toBe(false);
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  // A flag reset by the next picture would save the first one's late bytes as it.
  it("a late read of a dropped picture is not taken for the next one", async () => {
    const SECOND_PATH = "/data/ink/ink-2.png";
    const SECOND = Uint8Array.from([...PNG_HEADER, 9, 9]);
    const reading = later<ArrayBuffer>();
    const opened = open({
      read: ({ path }) =>
        path === INK_PATH ? reading.promise : SECOND.slice().buffer,
    });
    await backWithPicture(opened);
    await waitFor(() => expect(opened.d.calls(INK_READ)).toHaveLength(1));
    tapNoClick(dropButton());
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    await waitFor(() => expect(opened.d.calls(INK_WRITE)).toHaveLength(2));
    await act(async () => {
      opened.endPad({ text: " more", inkPath: SECOND_PATH });
    });
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    await act(async () => {
      reading.resolve(PNG.slice().buffer);
    });
    await longEnoughToHash();
    expect(opened.place.parts).toHaveLength(1);
    expect(opened.held.files.map((f) => f.sha256)).toEqual([sha256(SECOND)]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: SECOND_PATH }]);
  });

  // Files clear with what was sent, so one added during a send would go nowhere.
  it("a picture returning during a send waits, and is saved only once the send ends", async () => {
    const opened = open();
    await padOpen(opened);
    act(() => opened.host.setSending(true));
    await act(async () => {
      opened.endPad({ text: "written", inkPath: INK_PATH });
    });
    await settle();
    await waitFor(() =>
      expect(screen.getByTestId("composer-held").textContent).toBe(
        PICTURE_WAITS,
      ),
    );
    expect(opened.d.calls(INK_READ)).toEqual([]);
    expect(opened.place.parts).toEqual([]);
    act(() => opened.host.setSending(false));
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    expect(opened.held.text).toContain("written");
    expect(opened.d.calls(INK_READ)).toEqual([{ path: INK_PATH }]);
  });
});

// A cancel at the "+" says "Not added" and forgets the file, which here is the
// person's only way back to a picture they believe is going with their words.
describe("a picture with nowhere yet to go", () => {
  const cases = [
    {
      how: "no project is open",
      setUp: () => ({
        place: new FakeAttachments("/work/hylla", true, { home: "/work" }),
        folder: null,
      }),
      picker: "project-picker",
      pick: "Open this project",
      opens: "/work/hylla",
    },
    {
      how: "the project has no folder for files",
      setUp: () => ({
        place: new FakeAttachments("/work/notes", false),
        folder: "/work/notes",
      }),
      picker: "attachment-folder-picker",
      pick: "Use this folder",
      opens: null,
    },
    {
      how: "the project has gone from the disk",
      setUp: () => {
        const place = new FakeAttachments("/work/hylla", true, {
          home: "/work",
        });
        return {
          place,
          folder: "/work/hylla",
          // Until the person opens a project, the save names the one that went.
          beforeSave: () => {
            if (place.opened === null) throw PROJECT_GONE;
          },
        };
      },
      picker: "project-picker",
      pick: "Open this project",
      opens: "/work/hylla",
    },
  ];

  /**
   * Presses the chooser's choice once it means `opens`. The project picker
   * learns its folder from the desktop after it shows, and its choice is
   * disabled until then. On the iPad its list then shows the home folder for
   * one render before it moves down to where the desktop started: a press in
   * that render opens the home folder, which the desktop refuses, and the
   * chooser stays open.
   */
  async function choose(
    chooser: HTMLElement,
    picker: string,
    pick: string,
    opens: string | null,
  ): Promise<void> {
    const button = within(chooser).getByRole("button", { name: pick });
    await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
    if (opens !== null) {
      await waitFor(() => {
        const listed = Array.from(
          chooser.querySelectorAll("[data-fs-path]"),
          (row) => row.getAttribute("data-fs-path") ?? "",
        );
        expect(listed.length).toBeGreaterThan(0);
        expect(listed.filter((p) => !p.startsWith(`${opens}/`))).toEqual([]);
        expect(within(chooser).getByTestId(`${picker}-path`).textContent).toBe(
          opens,
        );
      });
    }
    fireEvent.click(button);
  }

  it.each(cases)("when $how, asks, and the choice attaches it", async ({
    setUp,
    picker,
    pick,
    opens,
  }) => {
    const opened = open(setUp());
    await backWithPicture(opened);
    const chooser = await screen.findByTestId(picker);
    expect(sendHeld()).toBe(true);
    await choose(chooser, picker, pick, opens);
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    await waitFor(() => expect(sendHeld()).toBe(false));
    expect(screen.queryByText("Your picture is not attached")).toBeNull();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });

  it.each(
    cases,
  )("when $how, a cancel keeps the picture: Try again asks again", async ({
    setUp,
    picker,
    pick,
    opens,
  }) => {
    const opened = open(setUp());
    await backWithPicture(opened);
    const chooser = await screen.findByTestId(picker);
    fireEvent.click(within(chooser).getByRole("button", { name: "Cancel" }));
    const again = await screen.findByRole("button", { name: "Try again" });
    expect(screen.getByText("Your picture is not attached")).toBeTruthy();
    expect(sendHeld()).toBe(true);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);

    tapNoClick(again);
    const second = await screen.findByTestId(picker);
    await choose(second, picker, pick, opens);
    await waitFor(() => expect(opened.held.files).toHaveLength(1));
    await waitFor(() => expect(sendHeld()).toBe(false));
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  });

  it.each(
    cases,
  )("when $how, a cancel keeps the picture: Drop releases Send and deletes nothing", async ({
    setUp,
    picker,
  }) => {
    const opened = open(setUp());
    await backWithPicture(opened);
    const chooser = await screen.findByTestId(picker);
    fireEvent.click(within(chooser).getByRole("button", { name: "Cancel" }));
    await screen.findByRole("button", { name: "Try again" });
    expect(screen.getByTestId("composer-held").textContent).toBe(
      PICTURE_HOLDS_SEND,
    );
    tapNoClick(dropButton());
    expect(sendHeld()).toBe(false);
    await settle();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    expect(opened.held.files).toEqual([]);
  });
});

describe("the box going while a picture saves", () => {
  const leftSays = () => useLeftInk.getState().left.map((l) => l.says);

  // Nothing is left to attach it to, so the person is told once, and the only
  // copy the person can be sure of stays on the iPad.
  it("gone before the read answers, says one thing once and saves nothing", async () => {
    const reading = later<ArrayBuffer>();
    const opened = open({ read: () => reading.promise });
    render(<LeftInkAlerts />);
    await backWithPicture(opened);
    await waitFor(() => expect(opened.d.calls(INK_READ)).toHaveLength(1));
    opened.unmount();
    expect(leftSays()).toEqual([PICTURE_LEFT]);
    await act(async () => {
      reading.resolve(PNG.slice().buffer);
    });
    await settle();
    expect(leftSays()).toEqual([PICTURE_LEFT]);
    expect(opened.place.parts).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });

  it("gone before the save answers, says one thing once and discards nothing", async () => {
    const saving = later();
    const opened = open({ beforeSave: () => saving.promise });
    render(<LeftInkAlerts />);
    await backWithPicture(opened);
    await waitFor(() =>
      expect(opened.heard).toContain("hylla_attachment_save"),
    );
    opened.unmount();
    expect(leftSays()).toEqual([PICTURE_LEFT]);
    await act(async () => {
      saving.resolve();
    });
    await settle();
    expect(leftSays()).toEqual([PICTURE_LEFT]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(opened.place.saved.map((f) => f.path));
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });
});

// A payload crossing a bounded transport is tested at a realistic size: 3 MiB
// is a page of writing, and 17 MiB is a heavy full screen. Nothing here measures
// a real drawing; the iPad run owes that.
describe("a real page of handwriting", () => {
  it.each([
    { size: 3 * MIB, what: "a page of writing" },
    { size: 17 * MIB, what: "the worst case" },
  ])("$what crosses in parts the link can carry, in order and whole", async ({
    size,
  }) => {
    const picture = incompressible(size);
    let received = 0;
    const opened = open({
      read: () => picture.slice().buffer,
      savePart: ({ header, bytes }) => {
        received += bytes.byteLength;
        return received < header.total
          ? { state: "receiving", received }
          : savedAnswer(header, sha256(picture));
      },
    });
    await backWithPicture(opened);
    await waitFor(() => expect(opened.held.files).toHaveLength(1), {
      timeout: 20_000,
    });
    expect(opened.parts).toHaveLength(Math.ceil(size / SAVE_PART_BYTES));
    let offset = 0;
    const whole = new Uint8Array(size);
    for (const { header, bytes } of opened.parts) {
      expect(bytes.byteLength).toBeLessThanOrEqual(SAVE_PART_BYTES);
      expect(
        JSON.stringify(header).length + bytes.byteLength,
      ).toBeLessThanOrEqual(SHIPPED_MAX_FRAME);
      expect(header.offset).toBe(offset);
      expect(header.total).toBe(size);
      expect(header.name).toMatch(HANDWRITING_NAME);
      whole.set(bytes, offset);
      offset += bytes.byteLength;
    }
    expect(offset).toBe(size);
    expect(new Set(opened.parts.map((p) => p.header.upload)).size).toBe(1);
    expect(sha256(whole)).toBe(sha256(picture));
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    await landed(filesOf(opened));
    expect(opened.d.calls(INK_DISCARD)).toEqual([{ path: INK_PATH }]);
  }, 60_000);

  // The limit is the desktop's declared one: the person is told in its words,
  // keeps a way on, and the iPad keeps the only copy.
  it("over the declared limit is refused in words, with Drop still there", async () => {
    const opened = open({
      read: () => new Uint8Array(DEFAULT_MAX_BYTES + 1).buffer,
    });
    await backWithPicture(opened);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/over the 25\.0 MB limit/);
    expect(sendHeld()).toBe(true);
    expect(opened.held.files).toEqual([]);
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
    tapNoClick(within(alert).getByRole("button", { name: "Drop the picture" }));
    expect(sendHeld()).toBe(false);
    await longEnoughToHash();
    expect(opened.d.calls(INK_DISCARD)).toEqual([]);
  });
});
