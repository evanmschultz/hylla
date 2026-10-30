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

const MOBILE = "/Users/demo/code/hylla/mobile";
const BOOK = "/Users/demo/books/little-fox";

/** What each project owns: its own Spaces, terminals and tabs. */
export const WORLDS: Record<string, ProjectWorld> = {
  "hylla-mobile": {
    spaces: [meta("sp-obp", "O-B-P", MOBILE), meta("sp-rvl", "R-V-L", MOBILE)],
    activeSpace: "sp-obp",
    boardTab: 1,
    tabs: [
      board(1, "sp-obp"),
      terminal(2, "sp-obp", "Orch", MOBILE),
      terminal(3, "sp-obp", "B-oai1", MOBILE),
      terminal(4, "sp-obp", "B-oai2", MOBILE),
      terminal(5, "sp-obp", "B-ki1", MOBILE),
      picture(6, "sp-obp", "drawer-picker-open.png"),
      picture(7, "sp-obp", "drawer-picker-closed-with-a-long-name.png"),
      terminal(8, "sp-rvl", "P-oai1", MOBILE),
      terminal(9, "sp-rvl", "R-oai1", MOBILE),
      terminal(10, "sp-rvl", "V-oai1", MOBILE),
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

export const FILES: Record<string, DemoEntry[]> = {
  [MOBILE]: [
    { name: "src", kind: "dir" },
    { name: "ios", kind: "dir" },
    { name: "attachments", kind: "dir" },
    { name: "README.md", kind: "file" },
    { name: "package.json", kind: "file" },
  ],
  [`${MOBILE}/src`]: [
    { name: "drawer", kind: "dir" },
    { name: "PhoneNav.tsx", kind: "file" },
    { name: "ProjectPicker.tsx", kind: "file" },
    { name: "main.tsx", kind: "file" },
  ],
  [BOOK]: [
    { name: "chapters", kind: "dir" },
    { name: "art", kind: "dir" },
    { name: "outline.md", kind: "file" },
  ],
};

export const CHANGED: Record<string, string[]> = {
  [MOBILE]: ["src/ProjectPicker.tsx", "src/PhoneNav.tsx"],
  [BOOK]: ["chapters/chapter-02.md"],
};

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
  author: "orch",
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
};

const MOBILE_CARD = "hylla.work@hylla-mobile/card/drawer-copy";

/**
 * Hylla's card as the mobile board knows it while the linking card is open:
 * in a hidden column, so the board draws none of Hylla's cards (no merged
 * board), and known only so today's Links row names its project and title.
 */
export const LINKED_CARD_SEEN = {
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
  "hylla-mobile": {
    columns: COLUMNS,
    runs: [],
    cards: [],
    person: "developer",
    recipients_default: ["orch"],
    free_cards: [
      card(MOBILE_CARD, "Drawer picker wording", "ready", 0, {
        body: `Use the same words as [${LINKED_CARD.project} › ${LINKED_CARD.title}](./ref/x) on the Hylla board.`,
        links: [{ key: "x", target: { kind: "card", id: LINKED_CARD.id } }],
      }),
      card("m/2", "Nested picker keyboard order", "ready", 1),
      card("m/3", "Branch rows: contrast", "ready", 2),
      card("m/4", "Drawer keeps bottom bar", "running", 3),
      card("m/5", "Selected path in drawer header", "running", 4),
      card("m/6", "Long project names wrap", "running", 5),
      card("m/7", "Q: picker placement", "waiting_on_human", 6),
      card("m/8", "Phone safe areas", "done", 7),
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

export const LINKED_CARD_ON_MOBILE = MOBILE_CARD;

/* -------------------------------------------------------- applets */

export const STANDALONE_APPLET = {
  name: "Learning quiz",
  line: "A standalone applet: it belongs to no project.",
  question: "Question 2 of 5 — What does the little fox find first?",
  answers: ["A red mitten", "A paper boat", "A sleeping owl"],
};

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
  text("h1", "user", "How do I add the quiz applet to this project?"),
  text(
    "h2",
    "assistant",
    "Open **Applets** in the sidebar and choose **Pin to this project**. Pinning only lists it here. It does not open the project's files to the applet.",
  ),
  text("h3", "user", "Let this board link to cards on the Hylla board."),
  text(
    "h4",
    "assistant",
    "That is a project setting, so I asked first. A settings request is on your board: **Links to other projects' cards** for Hylla mobile. Nothing changes until you say yes.",
  ),
  text("h5", "user", "Make the sidebar text a little bigger."),
  text(
    "h6",
    "assistant",
    "Done, for you only: sidebar text 13 → 15 px. Say **undo** to put it back.",
  ),
];
