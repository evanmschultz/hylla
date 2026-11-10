/**
 * Synthetic content for the navigation DEMO. Nothing here is read from a real
 * corpus, board, terminal or folder: every name is fixed, so each picture
 * renders the same data and differs only in the state it is about.
 */

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import type { SpaceMeta } from "@/modules/spaces/lib/store";
import type { Tab, TerminalTab } from "@/modules/tabs";
import type { UIMessage } from "@ai-sdk/react";

/** One row of the project picker's tree: a project or one of its branches. */
export type TreeNode =
  | {
      kind: "project";
      id: string;
      name: string;
      root: string;
      children: TreeNode[];
    }
  | { kind: "branch"; id: string; name: string; project: string };

const branch = (project: string, name: string): TreeNode => ({
  kind: "branch",
  id: `${project}@${name}`,
  name,
  project,
});

/**
 * Two top-level projects (siblings). Hylla holds two branches and two nested
 * projects; one nested project holds branches of its own. No order, storage
 * or inheritance is implied by where a row sits.
 */
export const TREE: TreeNode[] = [
  {
    kind: "project",
    id: "hylla",
    name: "Hylla",
    root: "/Users/demo/code/hylla",
    children: [
      branch("hylla", "main"),
      branch("hylla", "work/navigation"),
      {
        kind: "project",
        id: "hylla-mobile",
        name: "Hylla mobile",
        root: "/Users/demo/code/hylla/mobile",
        children: [
          branch("hylla-mobile", "main"),
          branch("hylla-mobile", "work/drawer"),
        ],
      },
      {
        kind: "project",
        id: "bage",
        name: "bage",
        root: "/Users/demo/code/hylla/bage",
        children: [branch("bage", "main")],
      },
    ],
  },
  {
    kind: "project",
    id: "book",
    name: "Children’s book",
    root: "/Users/demo/books/little-fox",
    children: [branch("book", "main")],
  },
];

/** The path from the top of the tree to `id`, each step a row of the tree. */
export function pathTo(id: string, nodes: TreeNode[] = TREE): TreeNode[] {
  for (const n of nodes) {
    if (n.id === id) return [n];
    if (n.kind === "project") {
      const below = pathTo(id, n.children);
      if (below.length > 0) return [n, ...below];
    }
  }
  return [];
}

/** The project a selected branch belongs to. */
export function projectOf(
  branchId: string,
): Extract<TreeNode, { kind: "project" }> {
  const path = pathTo(branchId);
  const owner = path[path.length - 2];
  if (owner?.kind !== "project")
    throw new Error(`DEMO: ${branchId} names no branch of a project`);
  return owner;
}

export const NESTED_SELECTION = "hylla-mobile@work/drawer";
export const SIBLING_SELECTION = "book@main";

/* -------------------------------------------------------- tabs and spaces */

let leaf = 100;
function terminal(
  id: number,
  spaceId: string,
  name: string,
  cwd: string,
): TerminalTab {
  leaf += 1;
  return {
    id,
    spaceId,
    kind: "terminal",
    title: name,
    customTitle: name,
    cwd,
    paneTree: { kind: "leaf", id: leaf, cwd },
    activeLeafId: leaf,
  };
}

function picture(id: number, spaceId: string, file: string): Tab {
  return {
    id,
    spaceId,
    kind: "editor",
    title: file,
    path: `/Users/demo/code/hylla/mobile/attachments/${file}`,
    dirty: false,
    preview: false,
  };
}

const board = (id: number, spaceId: string): Tab => ({
  id,
  spaceId,
  kind: "kanban",
  title: "Board",
});

type ProjectWorld = {
  spaces: SpaceMeta[];
  activeSpace: string;
  tabs: Tab[];
  boardTab: number;
};

const meta = (id: string, name: string, root: string): SpaceMeta => ({
  id,
  name,
  root,
  env: { kind: "local" },
  createdAt: 1,
  updatedAt: 1,
});

const HYLLA = "/Users/demo/code/hylla";
const MOBILE = "/Users/demo/code/hylla/mobile";
const BAGE = "/Users/demo/code/hylla/bage";
const BOOK = "/Users/demo/books/little-fox";

/** What each project owns: its own Spaces, terminals and tabs. */
export const WORLDS: Record<string, ProjectWorld> = {
  hylla: {
    spaces: [meta("sp-graph", "Graph", HYLLA), meta("sp-gate", "Gate", HYLLA)],
    activeSpace: "sp-graph",
    boardTab: 31,
    tabs: [
      board(31, "sp-graph"),
      terminal(32, "sp-graph", "Demo planner", HYLLA),
      terminal(33, "sp-graph", "Demo builder", HYLLA),
      {
        id: 34,
        spaceId: "sp-graph",
        kind: "markdown",
        title: "overview.md",
        path: `${HYLLA}/docs/overview.md`,
      },
      terminal(35, "sp-gate", "Demo gate", HYLLA),
    ],
  },
  bage: {
    spaces: [meta("sp-storage", "Storage", BAGE)],
    activeSpace: "sp-storage",
    boardTab: 41,
    tabs: [
      board(41, "sp-storage"),
      terminal(42, "sp-storage", "Demo tests", BAGE),
    ],
  },
  "hylla-mobile": {
    spaces: [meta("sp-obp", "O-B-P", MOBILE), meta("sp-rvl", "R-V-L", MOBILE)],
    activeSpace: "sp-obp",
    boardTab: 1,
    tabs: [
      board(1, "sp-obp"),
      terminal(2, "sp-obp", "Demo lead", MOBILE),
      terminal(3, "sp-obp", "Demo builder 1", MOBILE),
      terminal(4, "sp-obp", "Demo builder 2", MOBILE),
      terminal(5, "sp-obp", "Demo builder 3", MOBILE),
      picture(6, "sp-obp", "drawer-picker-open.png"),
      picture(7, "sp-obp", "drawer-picker-closed-with-a-long-name.png"),
      terminal(8, "sp-rvl", "Demo planner", MOBILE),
      terminal(9, "sp-rvl", "Demo researcher", MOBILE),
      terminal(10, "sp-rvl", "Demo checker", MOBILE),
    ],
  },
  book: {
    spaces: [meta("sp-drafts", "Drafts", BOOK)],
    activeSpace: "sp-drafts",
    boardTab: 21,
    tabs: [
      board(21, "sp-drafts"),
      terminal(22, "sp-drafts", "zsh", BOOK),
      {
        id: 23,
        spaceId: "sp-drafts",
        kind: "markdown",
        title: "chapter-02.md",
        path: `${BOOK}/chapters/chapter-02.md`,
      },
    ],
  },
};

/* -------------------------------------------------------- files and git */

export type DemoEntry = { name: string; kind: "file" | "dir" };

/**
 * Each branch's files, by path from its project's root. Folders come from
 * these paths, so no folder can open empty, and two branches of one project
 * sharing a root still read differently.
 */
const BRANCH_FILES: Record<string, string[]> = {
  "hylla@main": [
    "crates/graph/Cargo.toml",
    "crates/graph/src/lib.rs",
    "app/package.json",
    "app/src/main.tsx",
    "docs/overview.md",
    "Cargo.toml",
    "README.md",
    "CHANGELOG.md",
  ],
  "hylla@work/navigation": [
    "crates/graph/Cargo.toml",
    "crates/graph/src/lib.rs",
    "app/package.json",
    "app/src/main.tsx",
    "app/src/ProjectPicker.tsx",
    "docs/overview.md",
    "Cargo.toml",
    "README.md",
    "navigation-notes.md",
  ],
  "hylla-mobile@main": [
    "src/PhoneNav.tsx",
    "src/main.tsx",
    "ios/Info.plist",
    "attachments/drawer-picker-closed.png",
    "package.json",
    "README.md",
    "CHANGELOG.md",
  ],
  "hylla-mobile@work/drawer": [
    "src/drawer/DrawerHead.tsx",
    "src/PhoneNav.tsx",
    "src/ProjectPicker.tsx",
    "src/main.tsx",
    "ios/Info.plist",
    "attachments/drawer-picker-open.png",
    "attachments/drawer-picker-closed-with-a-long-name.png",
    "package.json",
    "README.md",
    "drawer-notes.md",
  ],
  "bage@main": [
    "src/lib.rs",
    "src/store/mod.rs",
    "tests/round_trip.rs",
    "Cargo.toml",
    "README.md",
  ],
  "book@main": [
    "chapters/chapter-01.md",
    "chapters/chapter-02.md",
    "art/fox.png",
    "outline.md",
  ],
};

const BRANCH_CHANGES: Record<string, string[]> = {
  "hylla@main": ["crates/graph/src/lib.rs", "docs/overview.md"],
  "hylla@work/navigation": ["app/src/ProjectPicker.tsx", "navigation-notes.md"],
  "hylla-mobile@main": ["src/main.tsx", "CHANGELOG.md"],
  "hylla-mobile@work/drawer": ["src/ProjectPicker.tsx", "src/PhoneNav.tsx"],
  "bage@main": ["src/store/mod.rs"],
  "book@main": ["chapters/chapter-02.md"],
};

/** What `branchId` holds directly in folder `dir`; nothing for what is no folder of it. */
export function filesOf(branchId: string, dir: string): DemoEntry[] {
  const root = projectOf(branchId).root;
  const path = dir.replace(/\/+$/, "");
  if (path !== root && !path.startsWith(`${root}/`)) return [];
  const below = path === root ? "" : `${path.slice(root.length + 1)}/`;
  const found = new Map<string, DemoEntry["kind"]>();
  for (const file of BRANCH_FILES[branchId] ?? []) {
    if (!file.startsWith(below)) continue;
    const [name, ...deeper] = file.slice(below.length).split("/");
    found.set(name, deeper.length > 0 ? "dir" : "file");
  }
  return [...found].map(([name, kind]) => ({ name, kind }));
}

/** The paths from its root that `branchId` has changed. */
export function changedOf(branchId: string): string[] {
  return BRANCH_CHANGES[branchId] ?? [];
}

/**
 * The branch a repository root answers for: the selected one when it is that
 * root's, else that project's first.
 */
export function branchAt(root: string, selected: string): string | null {
  if (projectOf(selected).root === root) return selected;
  const walk = (nodes: TreeNode[]): string | null => {
    for (const n of nodes) {
      if (n.kind !== "project") continue;
      if (n.root === root) {
        const own = n.children.find((c) => c.kind === "branch");
        if (own) return own.id;
      }
      const below = walk(n.children);
      if (below) return below;
    }
    return null;
  };
  return walk(TREE);
}

/* -------------------------------------------------------- boards */

const card = (
  id: string,
  title: string,
  column: string,
  position: number,
  extra: Partial<KanbanFreeCard> = {},
): KanbanFreeCard => ({
  id,
  title,
  column,
  branch: null,
  body: "",
  version: `v-${id}`,
  author: "demo",
  created_seq: position + 1,
  topped_seq: position + 1,
  updated_seq: position + 1,
  comments: [],
  questions: [],
  outcomes: [],
  position,
  ...extra,
});

const COLUMNS = [
  { name: "ready", label: "Ready", position: 0 },
  { name: "running", label: "Running", position: 1 },
  { name: "waiting_on_human", label: "Waiting on you", position: 2 },
  { name: "done", label: "Done", position: 3 },
];

/** The card on Hylla's own board that the mobile board links to. */
export const LINKED_CARD = {
  id: "hylla.work@hylla/card/spaces-copy",
  title: "Spaces menu copy",
  project: "Hylla",
  /** The branch following a link to this card lands on. */
  home: "hylla@main",
};

const MOBILE_CARD = "hylla.work@hylla-mobile/card/drawer-copy";

const NAMES_LINKED_CARD = `Use the same words as [${LINKED_CARD.project} › ${LINKED_CARD.title}](./ref/x) on the Hylla board.`;

/**
 * Hylla's card as the mobile board knows it while links are allowed: in a
 * hidden column, so the board draws none of Hylla's cards (no merged board),
 * and known only so today's Links row names its project and title.
 */
const LINKED_CARD_SEEN = {
  column: {
    name: "other-project",
    label: "On Hylla’s board",
    position: 4,
    hidden: true,
  },
  card: (): KanbanFreeCard =>
    card(
      LINKED_CARD.id,
      `${LINKED_CARD.project} › ${LINKED_CARD.title}`,
      "other-project",
      9,
    ),
};

export const BOARDS: Record<string, KanbanBoard> = {
  hylla: {
    columns: COLUMNS,
    runs: [],
    cards: [],
    person: "developer",
    recipients_default: ["orch"],
    free_cards: [
      card(LINKED_CARD.id, LINKED_CARD.title, "ready", 0, {
        body: "Demo card: the words the Spaces menu and the drawer picker share.",
      }),
      card("h/2", "Graph view keyboard order", "ready", 1),
      card("h/3", "Demo summary queue wording", "running", 2),
      card("h/4", "Q: demo sample size", "waiting_on_human", 3),
      card("h/5", "Demo gate colours", "done", 4),
    ],
  },
  bage: {
    columns: COLUMNS,
    runs: [],
    cards: [],
    person: "developer",
    recipients_default: ["orch"],
    free_cards: [
      card("g/1", "Demo round trip fixture", "ready", 0),
      card("g/2", "Demo store error words", "running", 1),
      card("g/3", "Demo release tag notes", "done", 2),
    ],
  },
  "hylla-mobile": {
    columns: COLUMNS,
    runs: [],
    cards: [],
    person: "developer",
    recipients_default: ["orch"],
    free_cards: [
      card(MOBILE_CARD, "Drawer picker wording", "ready", 0, {
        // No links on the card, so its words stay and nothing follows them.
        body: `${NAMES_LINKED_CARD} Links to other projects’ cards are off here, so this only names it.`,
      }),
      card("m/2", "Nested picker keyboard order", "ready", 1),
      card("m/3", "Branch rows: contrast", "ready", 2),
      card("m/4", "Drawer keeps bottom bar", "running", 3),
      card("m/5", "Selected path in drawer header", "running", 4),
      card("m/6", "Long project names wrap", "running", 5),
      card("m/7", "Demo question: picker placement", "waiting_on_human", 6),
      card("m/8", "Device safe areas", "done", 7),
      card("m/9", "Terminal names in the drawer", "done", 8),
    ],
  },
  book: {
    columns: COLUMNS,
    runs: [],
    cards: [],
    person: "developer",
    recipients_default: ["orch"],
    free_cards: [
      card("b/1", "Chapter 2 art notes", "ready", 0),
      card("b/2", "Quiz questions for chapter 2", "running", 1),
      card("b/3", "Print proof", "done", 2),
    ],
  },
};

/** A project's board as its link setting draws it. */
export function boardOf(projectId: string, linksAllowed: boolean): KanbanBoard {
  const board = BOARDS[projectId];
  if (!board) throw new Error(`DEMO: no board for ${projectId}`);
  if (!linksAllowed || projectId !== "hylla-mobile") return board;
  return {
    ...board,
    columns: [...board.columns, LINKED_CARD_SEEN.column],
    free_cards: [
      ...board.free_cards.map((c) =>
        c.id === MOBILE_CARD
          ? {
              ...c,
              body: NAMES_LINKED_CARD,
              links: [
                {
                  key: "x",
                  target: { kind: "card" as const, id: LINKED_CARD.id },
                },
              ],
            }
          : c,
      ),
      LINKED_CARD_SEEN.card(),
    ],
  };
}

/* -------------------------------------------------------- applets */

export const STANDALONE_APPLET = {
  id: "learning-quiz",
  name: "Learning quiz",
  line: "A standalone applet: it belongs to no project.",
  question: "Question 2 of 5 — What does the little fox find first?",
  answers: ["A red mitten", "A paper boat", "A sleeping owl"],
};

/** What the pin picker offers; only the quiz has a page in this demo. */
export const DEMO_APPLETS: { id: string; name: string }[] = [
  STANDALONE_APPLET,
  { id: "reading-timer", name: "Reading timer" },
];

/* -------------------------------------------------------- helper chat */

const text = (
  id: string,
  role: "user" | "assistant",
  body: string,
): UIMessage => ({
  id,
  role,
  parts: [{ type: "text", text: body }],
});

export const HELPER_MESSAGES: UIMessage[] = [
  text(
    "h0",
    "assistant",
    "DEMO. Every line here is fixed text: no model or tool runs, and this window has no box to type in.",
  ),
  text("h1", "user", "How do I add the quiz applet to this project?"),
  text(
    "h2",
    "assistant",
    "Open **Applets** in the sidebar and choose **Pin Learning quiz**. Pinning only lists it here. It does not open the project's files to the applet.",
  ),
  text("h3", "user", "Let this board link to cards on the Hylla board."),
  text(
    "h4",
    "assistant",
    "That is a project setting. Find **Links to other projects' cards** in this project's board settings. Nothing changes until you switch it.",
  ),
  text("h5", "user", "Make the sidebar text a little bigger."),
  text(
    "h6",
    "assistant",
    "DEMO: this is only a line of text, so the sidebar stays as it is. A real helper could offer that change, for you only.",
  ),
];
