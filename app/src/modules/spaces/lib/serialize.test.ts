import { VIEW_NAME } from "@/lib/viewNames";
import {
  forgetLinkedFiles,
  linkedFile,
  linkFile,
} from "@/modules/editor/lib/linkedFiles";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import type { PaneNode } from "@/modules/terminal/lib/panes";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { afterEach, describe, expect, it } from "vitest";
import { hydrateTabs, type SerializedTab, serializeTabs } from "./serialize";

function counter(start = 100): () => number {
  let n = start;
  return () => n++;
}

function leafIdsOf(node: PaneNode): number[] {
  return node.kind === "leaf" ? [node.id] : node.children.flatMap(leafIdsOf);
}

function term(over: Partial<Extract<Tab, { kind: "terminal" }>>): Tab {
  return {
    id: 1,
    kind: "terminal",
    spaceId: "s1",
    title: "shell",
    paneTree: { kind: "leaf", id: 2, cwd: "/a" },
    activeLeafId: 2,
    ...over,
  } as Tab;
}

describe("relaunch keeps the Welcome tab (C9)", () => {
  it("saves it, and brings it back as Welcome, never as a shell", () => {
    const tabs: Tab[] = [
      { id: 1, kind: "home", spaceId: "s1", title: "Welcome" },
      term({ id: 3 }),
    ];
    const saved = serializeTabs(tabs);
    expect(saved[0]).toEqual({ kind: "home" });
    const back = hydrateTabs(saved, "s1", counter());
    expect(back.map((t) => [t.kind, t.title])).toEqual([
      ["home", "Welcome"],
      ["terminal", "a"],
    ]);
  });
});

describe("relaunch keeps a card's file readable (DL-456)", () => {
  const PAPER = {
    attachment_id: "hylla.work@main/attachment/paper",
    file_name: "paper.pdf",
    size: 2048,
    sha256: "a".repeat(64),
    media_type: "application/pdf",
    author: "orchestrator",
  };
  const PATH = "/work/hylla/.hylla/attachments/paper.pdf";
  // Links are module state: one left by a failed test reads as linked in the
  // next.
  afterEach(() => forgetLinkedFiles());

  it("saves the attachment a file was read by, and links it again by that id", () => {
    linkFile(PATH, {
      mediaType: PAPER.media_type,
      read: async () => new ArrayBuffer(0),
      attachment: PAPER,
    });
    const tabs: Tab[] = [
      {
        id: 1,
        kind: "editor",
        spaceId: "s1",
        title: "paper.pdf",
        path: PATH,
        dirty: false,
        preview: false,
      },
    ];
    const saved = serializeTabs(tabs);
    expect(saved).toEqual([{ kind: "editor", path: PATH, attachment: PAPER }]);
    // A relaunch: nothing is linked any more.
    forgetLinkedFiles();
    const back = hydrateTabs(saved, "s1", counter());
    expect(back.map((t) => t.kind)).toEqual(["editor"]);
    const again = linkedFile(PATH);
    expect(again?.attachment).toEqual(PAPER);
    expect(again?.mediaType).toBe("application/pdf");
    expect(again?.card).toBeUndefined();
  });

  // The card is opened again under the file, so back from it is the card.
  it("saves the card a file was opened from, and links it again with that card", () => {
    const CARD = "hylla.work@main/card/files";
    linkFile(PATH, {
      mediaType: PAPER.media_type,
      read: async () => new ArrayBuffer(0),
      attachment: PAPER,
      cardId: CARD,
    });
    const saved = serializeTabs([
      {
        id: 1,
        kind: "markdown",
        spaceId: "s1",
        title: "paper.pdf",
        path: PATH,
      } as Tab,
    ]);
    expect(saved).toEqual([
      { kind: "markdown", path: PATH, attachment: PAPER, cardId: CARD },
    ]);
    forgetLinkedFiles();
    hydrateTabs(saved, "s1", counter());
    expect(linkedFile(PATH)?.cardId).toBe(CARD);
    expect(linkedFile(PATH)?.attachment).toEqual(PAPER);
  });

  it("a file read from disk is saved as its path alone", () => {
    const saved = serializeTabs([
      {
        id: 1,
        kind: "editor",
        spaceId: "s1",
        title: "a.ts",
        path: "/a/a.ts",
        dirty: false,
        preview: false,
      },
    ]);
    expect(saved).toEqual([{ kind: "editor", path: "/a/a.ts" }]);
  });

  it("a saved attachment that is not one restores the tab unlinked", () => {
    const back = hydrateTabs(
      [
        {
          kind: "editor",
          path: PATH,
          attachment: { attachment_id: 7 },
        } as unknown as SerializedTab,
      ],
      "s1",
      counter(),
    );
    expect(back.map((t) => t.kind)).toEqual(["editor"]);
    expect(linkedFile(PATH)).toBeUndefined();
  });
});

describe("relaunch keeps phone tabs", () => {
  it("restore_keeps_graph_and_kanban_tabs", () => {
    const tabs: Tab[] = [
      { id: 1, kind: "graph", spaceId: "s1", title: "Graph" },
      { id: 2, kind: "kanban", spaceId: "s1", title: "Board" },
    ];
    const saved = serializeTabs(tabs);
    expect(saved).toEqual([
      { kind: "feature", feature: "graph" },
      { kind: "feature", feature: "kanban" },
    ]);
    const back = hydrateTabs(saved, "s1", counter());
    expect(back.map((t) => [t.kind, t.title, t.cold])).toEqual([
      ["graph", VIEW_NAME.graph, true],
      ["kanban", VIEW_NAME.kanban, true],
    ]);
  });

  it("restore_reattaches_desktop_session_tabs", () => {
    const connection = {} as RemoteTarget["connection"];
    const saved = serializeTabs([
      term({
        id: 1,
        title: "desktop 7",
        customTitle: "desktop 7",
        remote: { connection, sessionId: 7 },
      }),
    ]);
    // The name a build gave the terminal is not saved: only a reader's own is.
    expect(saved).toEqual([{ kind: "desktop-session", sessionId: 7 }]);
    expect(
      serializeTabs([
        term({
          id: 1,
          title: "Terminal 7",
          customTitle: "Terminal 7",
          remote: { connection, sessionId: 7 },
        }),
        term({
          id: 2,
          title: "deploy",
          customTitle: "deploy",
          remote: { connection, sessionId: 8 },
        }),
      ]),
    ).toEqual([
      { kind: "desktop-session", sessionId: 7 },
      { kind: "desktop-session", sessionId: 8, customTitle: "deploy" },
    ]);
    const asked: number[] = [];
    const back = hydrateTabs(saved, "s1", counter(), (sessionId) => {
      asked.push(sessionId);
      return { connection, sessionId };
    });
    expect(asked).toEqual([7]);
    expect(back).toHaveLength(1);
    const tab = back[0];
    expect(tab.kind).toBe("terminal");
    if (tab.kind !== "terminal") return;
    expect(tab.remote?.sessionId).toBe(7);
    expect(tab.title).toBe("Terminal 7");
    expect(tab.cold).toBe(true);

    // A file an earlier build wrote names the terminal in that build's words;
    // it comes back under this build's, and a reader's own name comes back.
    const earlier = hydrateTabs(
      [
        { kind: "desktop-session", sessionId: 7, customTitle: "desktop 7" },
        { kind: "desktop-session", sessionId: 8, customTitle: "deploy" },
        { kind: "desktop-session", sessionId: 9, customTitle: "desktop 7" },
      ],
      "s1",
      counter(),
      (sessionId) => ({ connection, sessionId }),
    );
    expect(earlier.map((t) => t.title)).toEqual([
      "Terminal 7",
      "deploy",
      "desktop 7",
    ]);
  });

  it("keeps which shell a desktop tab showed, so a reused number is caught", () => {
    const connection = {} as RemoteTarget["connection"];
    const saved = serializeTabs([
      term({ id: 1, remote: { connection, sessionId: 1, shellPid: 4242 } }),
    ]);
    expect(saved).toEqual([
      { kind: "desktop-session", sessionId: 1, shellPid: 4242 },
    ]);
    const asked: [number, number | undefined][] = [];
    const back = hydrateTabs(saved, "s1", counter(), (sessionId, shellPid) => {
      asked.push([sessionId, shellPid]);
      return { connection, sessionId, shellPid };
    });
    const tab = back[0];
    expect({
      asked,
      pid: tab.kind === "terminal" ? tab.remote?.shellPid : null,
    }).toEqual({ asked: [[1, 4242]], pid: 4242 });
  });

  it("brings one desktop shell saved several times back as one tab", () => {
    const connection = {} as RemoteTarget["connection"];
    const back = hydrateTabs(
      [
        { kind: "desktop-session", sessionId: 2, shellPid: 200 },
        { kind: "desktop-session", sessionId: 2, shellPid: 200 },
        { kind: "desktop-session", sessionId: 3, shellPid: 300 },
        { kind: "desktop-session", sessionId: 2, shellPid: 200 },
      ],
      "s1",
      counter(),
      (sessionId, shellPid) => ({ connection, sessionId, shellPid }),
    );
    expect(
      back.map((t) => (t.kind === "terminal" ? t.remote?.sessionId : null)),
    ).toEqual([2, 3]);
  });

  // DL-645 item 1: the phone never owns a terminal. A tab an earlier build
  // saved on a shell the phone opened comes back as the mirror of that
  // shell, which the desktop holds as its own: one row, the same terminal,
  // never a phantom that starts a new shell. One saved with no shell started
  // none and does not come back.
  it("brings a phone's own saved terminal back as the mirror of its shell", () => {
    const connection = {} as RemoteTarget["connection"];
    const asked: [number, number | undefined][] = [];
    const back = hydrateTabs(
      [
        {
          kind: "terminal",
          tree: {
            kind: "split",
            dir: "row",
            children: [
              { kind: "leaf", cwd: "/w", pty: 3 },
              { kind: "leaf", cwd: "/w", pty: 5, active: true },
            ],
          },
        },
        { kind: "terminal", tree: { kind: "leaf", cwd: "/w" } },
        {
          kind: "terminal",
          tree: { kind: "leaf", cwd: "/w", pty: 9 },
          customTitle: "deploy",
        },
      ],
      "s1",
      counter(),
      (sessionId, shellPid) => {
        asked.push([sessionId, shellPid]);
        return { connection, sessionId, shellPid };
      },
    );
    expect({
      asked,
      tabs: back.map((t) =>
        t.kind === "terminal"
          ? {
              mirrors: t.remote?.sessionId,
              title: t.title,
              panes: leafIdsOf(t.paneTree).length,
            }
          : t.kind,
      ),
    }).toEqual({
      asked: [
        [5, undefined],
        [9, undefined],
      ],
      tabs: [
        { mirrors: 5, title: "Terminal 5", panes: 1 },
        { mirrors: 9, title: "deploy", panes: 1 },
      ],
    });
  });

  it("restore_without_a_desktop_link_skips_session_tabs", () => {
    const back = hydrateTabs(
      [{ kind: "desktop-session", sessionId: 7 }],
      "s1",
      counter(),
    );
    expect(back).toEqual([]);
  });
});

describe("serializeTabs", () => {
  it("drops private terminals and transient kinds", () => {
    const tabs: Tab[] = [
      term({ id: 1 }),
      term({ id: 3, private: true }),
      {
        id: 5,
        kind: "git-diff",
        spaceId: "s1",
        title: "d",
        path: "/a/x",
        repoRoot: "/a",
        mode: "+",
        originalPath: null,
      },
      {
        id: 7,
        kind: "editor",
        spaceId: "s1",
        title: "x",
        path: "/a/x.ts",
        dirty: false,
        preview: false,
      },
    ];
    const out = serializeTabs(tabs);
    expect(out.map((t) => t.kind)).toEqual(["terminal", "editor"]);
  });

  it("marks the active leaf in a split tree", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 10,
      dir: "row",
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    };
    const [s] = serializeTabs([term({ paneTree: tree, activeLeafId: 12 })]);
    const node = s as Extract<SerializedTab, { kind: "terminal" }>;
    expect(node.tree.kind).toBe("split");
    if (node.tree.kind === "split") {
      expect(node.tree.children[1]).toMatchObject({ cwd: "/b", active: true });
      expect(node.tree.children[0]).not.toHaveProperty("active");
    }
  });
});

describe("hydrateTabs", () => {
  // Proof 4 (d24): a tab whose shell ended while the app was away came back
  // as "workspace", where it had read "workspace · zsh". The service no longer
  // names a shell that is gone, so the tab keeps the name it was last shown by.
  it("keeps the name a terminal tab was last shown by, for a shell that is gone", () => {
    const saved = serializeTabs([
      term({ cwd: "/u/workspace", sessionTitle: "workspace · zsh" }),
    ]);
    const [back] = hydrateTabs(saved, "s1", counter());
    expect(back.kind === "terminal" && back.sessionTitle).toBe(
      "workspace · zsh",
    );
    expect(labelFor(back)).toBe("workspace · zsh");
  });

  it("round-trips structure, cwd, blocks and active leaf", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 10,
      dir: "col",
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    };
    const tabs: Tab[] = [
      term({
        paneTree: tree,
        activeLeafId: 12,
        blocks: true,
        customTitle: "x",
      }),
    ];
    const serialized = serializeTabs(tabs);
    const [restored] = hydrateTabs(serialized, "s2", counter());
    expect(restored.kind).toBe("terminal");
    if (restored.kind !== "terminal") return;

    expect(restored.spaceId).toBe("s2");
    expect(restored.cold).toBe(true);
    expect(restored.blocks).toBe(true);
    expect(restored.customTitle).toBe("x");
    expect(restored.paneTree.kind).toBe("split");

    const leaves = leafIdsOf(restored.paneTree);
    expect(new Set(leaves).size).toBe(2);
    expect(leaves).toContain(restored.activeLeafId);
    // active leaf was the second one, which carried /b
    expect(restored.cwd).toBe("/b");
  });

  // DL-606: a split keeps the sizes the person dragged it to, through a
  // restart.
  it("round-trips the sizes the person gave a split", () => {
    const tree = {
      kind: "split",
      id: 10,
      dir: "row",
      sizes: [70, 30],
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    } as PaneNode;
    const [restored] = hydrateTabs(
      serializeTabs([term({ paneTree: tree, activeLeafId: 11 })]),
      "s2",
      counter(),
    );
    if (restored.kind !== "terminal") throw new Error("not a terminal");
    expect(restored.paneTree).toMatchObject({ kind: "split", sizes: [70, 30] });
  });

  // DL-615: what the build before an update saved, read back from the real
  // app (`tests/real-app/layout-update.test.ts`), the home folder made
  // generic. The build after it opens the split as the person left it.
  it("opens a split saved by the build before an update at its sizes", () => {
    const saved = [
      {
        kind: "terminal",
        tree: {
          dir: "row",
          sizes: [35, 65],
          kind: "split",
          children: [
            { pty: 1, kind: "leaf", cwd: "/work/workspace" },
            { kind: "leaf", active: true, pty: 2, cwd: "/work/workspace" },
          ],
        },
      },
    ] as unknown as SerializedTab[];
    const [restored] = hydrateTabs(saved, "s2", counter());
    if (restored.kind !== "terminal") throw new Error("not a terminal");
    expect(restored.paneTree).toMatchObject({ kind: "split", sizes: [35, 65] });
  });

  it("drops stored sizes that do not fit the split's panes", () => {
    const saved = [
      {
        kind: "terminal",
        tree: {
          kind: "split",
          dir: "row",
          sizes: [50, 30, 20],
          children: [{ kind: "leaf", active: true }, { kind: "leaf" }],
        },
      },
    ] as unknown as SerializedTab[];
    const [restored] = hydrateTabs(saved, "s2", counter());
    if (restored.kind !== "terminal") throw new Error("not a terminal");
    expect(restored.paneTree).not.toHaveProperty("sizes");
  });

  it("allocates fresh, unique, monotonic ids across all tabs and leaves", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 10,
      dir: "row",
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    };
    const serialized = serializeTabs([
      term({ id: 1, paneTree: tree, activeLeafId: 11 }),
      term({ id: 2 }),
    ]);
    const restored = hydrateTabs(serialized, "s1", counter(100));

    const ids: number[] = [];
    for (const t of restored) {
      ids.push(t.id);
      if (t.kind === "terminal") ids.push(...leafIdsOf(t.paneTree));
    }
    expect(new Set(ids).size).toBe(ids.length);
    expect(Math.min(...ids)).toBeGreaterThanOrEqual(100);
  });

  it("returns empty for corrupted input without throwing", () => {
    expect(hydrateTabs([] as SerializedTab[], "s1", counter())).toEqual([]);
    expect(
      hydrateTabs(null as unknown as SerializedTab[], "s1", counter()),
    ).toEqual([]);
  });

  it("hydrates editor/preview/markdown as cold with derived titles", () => {
    const serialized: SerializedTab[] = [
      { kind: "editor", path: "/a/foo.ts" },
      { kind: "preview", url: "http://localhost:5173/x" },
      { kind: "markdown", path: "/a/README.md" },
    ];
    const out = hydrateTabs(serialized, "s1", counter());
    expect(out.every((t) => t.cold === true)).toBe(true);
    expect(out.map((t) => t.title)).toEqual([
      "foo.ts",
      "localhost:5173",
      "README.md",
    ]);
  });
});
