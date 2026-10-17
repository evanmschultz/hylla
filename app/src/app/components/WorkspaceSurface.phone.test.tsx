// @vitest-environment jsdom

import { goBack } from "@/lib/back";
import { answerBoardRead } from "@/lib/boardSync.test-support";
import type {
  AttachmentTrust,
  KanbanAttachment,
  KanbanBoard,
} from "@/lib/hylla";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import type { Tab } from "@/modules/tabs";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { type ReactElement, useState } from "react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { useTabTrail } from "../tabTrail";
import { WorkspaceSurface } from "./WorkspaceSurface";

// The phone's workspace, its board view, the card, its file open and the tab
// trail run for real. Only the desktop answers, through Tauri's own IPC mock,
// at the true boundary. Installed before any module loads: some ask the
// desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

// The board still loads lazily, as the app loads it, but its module is in the
// cache before any test runs. Its first import is a cold transform that takes
// seconds under load; paid inside a test, it spent the test's whole time.
await import("@/features/kanban/KanbanPage");

// A kind Apple's viewer is not asked to mark up: a PNG, JPEG, HEIC or PDF on
// the phone opens there instead (DL-585), which `markup/PhoneMarkup.test.tsx`
// holds.
const SHOT: KanbanAttachment = {
  attachment_id: "hylla.work@main/attachment/a1",
  file_name: "choice-01.gif",
  size: 8,
  sha256: "0".repeat(64),
  media_type: "image/gif",
  author: "orchestrator",
};
const SHOT_PATH = "/Users/dev/project/shots/choice-01.gif";

function board(): KanbanBoard {
  return {
    columns: [{ name: "backlog", label: "Backlog", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [
      {
        id: "hylla.work@main/card/shots",
        title: "Phone files and keys",
        column: "backlog",
        branch: null,
        body: "",
        attachments: [SHOT],
        version: "v1",
        author: "orchestrator",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: 1,
        comments: [],
        questions: [],
        outcomes: [],
      },
    ],
  };
}

const trusted: AttachmentTrust = {
  attachment_id: SHOT.attachment_id,
  state: "trusted",
  file_name: SHOT.file_name,
  path: SHOT_PATH,
  size: SHOT.size,
  media_type: SHOT.media_type,
  sha256: SHOT.sha256,
  attached_by: "orchestrator",
  attached_to: "card",
  card_title: "Phone files and keys",
};

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

let reads: string[];
beforeEach(() => {
  vi.stubEnv("MODE", "mobile");
  reads = [];
  let mark = 0;
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "hylla_kanban_board_since":
        case "hylla_board_sync_settings":
        case "hylla_kanban_card":
          return answerBoardRead(cmd, args, board());
        case "hylla_kanban_board_mark":
          mark += 1;
          return { mark: String(mark) };
        case "hylla_workflow_events":
          return { items: [], truncated: false };
        case "hylla_attachment_trust":
          return trusted;
        case "hylla_attachment_read":
          reads.push(String(args.attachmentId));
          return args.offset === 0
            ? new ArrayBuffer(SHOT.size)
            : new ArrayBuffer(0);
        case "fs_read_file":
          return { kind: "binary", size: SHOT.size };
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  URL.createObjectURL = vi.fn(() => "blob:hylla/choice-01");
  URL.revokeObjectURL = vi.fn();
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllEnvs();
});

const BOARD_TAB: Tab = { id: 1, kind: "kanban", title: "Board", spaceId: "s" };

/**
 * The phone's workspace as the app holds it: its tabs, the one on show, the
 * trail back across them, and opening a file as a new editor tab in front.
 */
function Phone({
  onOpenFile,
}: {
  onOpenFile: (path: string, linked: LinkedFile) => void;
}): ReactElement {
  const [tabs, setTabs] = useState<Tab[]>([BOARD_TAB]);
  const [active, setActive] = useState(1);
  useTabTrail(active, setActive, (id) => tabs.some((t) => t.id === id));
  const none = () => {};
  return (
    <ThemeProvider>
      <div
        data-testid="tabs"
        data-open={tabs.map((t) => t.id).join(",")}
        data-shown={active}
      />
      <WorkspaceSurface
        tabs={tabs}
        activeId={active}
        activeTab={tabs.find((t) => t.id === active)}
        registerTerminalHandle={none}
        onSearchReady={none}
        onCwd={none}
        onExit={none}
        onFocusLeaf={none}
        onSplitSized={none}
        registerEditorHandle={none}
        onEditorDirtyChange={none}
        onEditorCloseTab={none}
        registerPreviewHandle={none}
        onPreviewUrlChange={none}
        onAiDiffAccept={none}
        onAiDiffReject={none}
        onOpenCommitFile={none}
        onGitHistorySearchHandle={none}
        onSetMarkdownView={none}
        onOpenGraph={none}
        onOpenTerminal={none}
        onOpenFile={(path, linked) => {
          onOpenFile(path, linked);
          setTabs((t) => [
            ...t,
            {
              id: 2,
              kind: "editor",
              title: "choice-01.gif",
              path,
              dirty: false,
              preview: false,
              spaceId: "s",
            },
          ]);
          setActive(2);
        }}
      />
    </ThemeProvider>
  );
}

async function openCardFile() {
  const onOpenFile = vi.fn<(path: string, linked: LinkedFile) => void>();
  const { container } = render(<Phone onOpenFile={onOpenFile} />);
  // Looked for in this render's own tree, never the whole document: a test
  // that has ended still polls here, and in the document it would find the
  // next test's card and open its file a second time.
  const card = await waitFor(() => {
    const el = container.querySelector<HTMLElement>(
      '[data-board-card-id="hylla.work@main/card/shots"]',
    );
    if (el === null) throw new Error("the board's card is not up yet");
    return el;
  });
  fireEvent.click(card);
  const detail = await screen.findByTestId("kanban-card-detail");
  const open = within(detail).getByRole("button", {
    name: "Open linked file choice-01.gif",
  });
  // The file opens once the desktop answers, outside the click's act. Held
  // inside one act until it lands, every render and effect it sets off has
  // run before the test goes on: the tab trail registers back only on a
  // second render, and a back pressed before it does nothing.
  await act(async () => {
    fireEvent.click(open);
    await vi.waitFor(() => expect(onOpenFile).toHaveBeenCalledTimes(1));
  });
  return onOpenFile;
}

// DL-599: a terminal's or an editor's own size reaches all of its view, not
// only the grid or the code: every view that draws code at the editor's size
// is the editor's, and no other view is either.
describe("the views a terminal's or an editor's own size reaches", () => {
  it("the terminal's view and the three views drawing code are marked; no other", () => {
    render(<Phone onOpenFile={() => {}} />);
    const marked = [...document.querySelectorAll("[data-font-surface]")]
      .map((el) => el.getAttribute("data-font-surface"))
      .filter((s) => s === "terminal" || s === "editor");
    expect(marked).toEqual(["terminal", "editor", "editor", "editor"]);
  });
});

describe("a card's file on the phone (DL-456)", () => {
  it("reaches the app's open from the board, with a read by its attachment id", async () => {
    const onOpenFile = await openCardFile();
    const [path, linked] = onOpenFile.mock.calls[0];
    expect(path).toBe(SHOT_PATH);
    await linked.read();
    expect(reads).toContain(SHOT.attachment_id);
  });

  it("goes back to the card with the file still open, and only then to the board", async () => {
    await openCardFile();
    const tabs = screen.getByTestId("tabs");
    expect([tabs.dataset.open, tabs.dataset.shown]).toEqual(["1,2", "2"]);
    // Back from the file: the board's tab, with its card still open.
    act(() => void goBack());
    expect(tabs.dataset.shown).toBe("1");
    expect(screen.getByTestId("kanban-card-detail")).toBeTruthy();
    // Back is not close: the file is still open, with nothing dropped.
    expect(screen.getByTestId("tabs").dataset.open).toBe("1,2");
    // Back from the card: the board.
    act(() => void goBack());
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(screen.getByTestId("tabs").dataset.open).toBe("1,2");
  });
});
