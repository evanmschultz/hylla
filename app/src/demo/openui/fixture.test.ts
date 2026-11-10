// @vitest-environment jsdom

import { describe, expect, it } from "vitest";
import {
  allBranches,
  allProjects,
  BRANCH_IDS,
  PROJECT_IDS,
} from "./boot.test-support";
import {
  BOARDS,
  changedOf,
  filesOf,
  HELPER_MESSAGES,
  LINKED_CARD,
  projectOf,
  WORLDS,
} from "./fixture";
import { readScene } from "./scene";

/** The tree this file ranges over, named apart from the code walking it. */
describe("the demo's tree", () => {
  it("is the expected four projects and six branches", () => {
    expect(allProjects().map((p) => p.id)).toEqual(PROJECT_IDS);
    expect(allBranches()).toEqual(BRANCH_IDS);
  });
});

describe("a page with nothing to throw on", () => {
  it.each(PROJECT_IDS)("%s has a world of its own", (id) => {
    const world = WORLDS[id];
    expect(world, `no WORLDS entry for ${id}`).toBeDefined();
    expect(world.spaces.map((s) => s.id)).toContain(world.activeSpace);
    expect(
      world.tabs.find((t) => t.id === world.boardTab)?.kind,
      `${id}'s boardTab is not its board`,
    ).toBe("kanban");
  });

  it.each(PROJECT_IDS)("%s has a board of its own", (id) => {
    const board = BOARDS[id];
    expect(board, `no BOARDS entry for ${id}`).toBeDefined();
    expect(board.columns.length).toBeGreaterThan(0);
    expect(board.free_cards.length).toBeGreaterThan(0);
  });
});

describe("what a project owns is its alone", () => {
  const owners = PROJECT_IDS.flatMap((a, i) =>
    PROJECT_IDS.slice(i + 1).map((b) => [a, b] as const),
  );
  const held = <T>(table: Record<string, T>, id: string): T => {
    const entry = table[id];
    expect(entry, `nothing held for ${id}`).toBeDefined();
    return entry;
  };
  const expectApart = (a: string[], b: string[]) =>
    expect(a.filter((x) => b.includes(x))).toEqual([]);

  it("ranges over every pair of projects", () => {
    expect(owners).toHaveLength(6);
  });

  it.each(owners)("%s and %s hold different worlds", (a, b) => {
    const [one, two] = [held(WORLDS, a), held(WORLDS, b)];
    expect(one).not.toBe(two);
    expect(one).not.toEqual(two);
    expectApart(
      one.spaces.map((s) => s.id),
      two.spaces.map((s) => s.id),
    );
    expectApart(
      one.spaces.map((s) => s.name),
      two.spaces.map((s) => s.name),
    );
  });

  it.each(owners)("%s and %s hold different boards", (a, b) => {
    const [one, two] = [held(BOARDS, a), held(BOARDS, b)];
    expect(one).not.toBe(two);
    expect(one).not.toEqual(two);
    expectApart(
      one.free_cards.map((c) => c.id),
      two.free_cards.map((c) => c.id),
    );
    expectApart(
      one.free_cards.map((c) => c.title),
      two.free_cards.map((c) => c.title),
    );
  });

  it.each(
    PROJECT_IDS,
  )("%s's Spaces and terminals sit in its own folder", (id) => {
    const world = held(WORLDS, id);
    const root = allProjects().find((p) => p.id === id)?.root;
    for (const space of world.spaces) expect(space.root).toBe(root);
    for (const tab of world.tabs) {
      if (tab.kind === "terminal") {
        expect(String(tab.cwd).startsWith(String(root))).toBe(true);
      }
    }
  });
});

describe("the query", () => {
  it.each([
    ["", "desktop", "landscape", "baseline"],
    ["?device=desktop", "desktop", "landscape", "baseline"],
    ["?device=iphone", "iphone", "portrait", "picker-open"],
    ["?device=ipad", "ipad", "portrait", "picker-open"],
    ["?device=ipad&orient=compact", "ipad", "compact", "picker-open"],
    ["?device=iphone&shot=drawer-shut", "iphone", "portrait", "drawer-shut"],
    ["?shot=files", "desktop", "landscape", "files"],
    ["?orient=landscape", "desktop", "landscape", "baseline"],
  ])("%s fills what is absent", (query, device, orient, id) => {
    const scene = readScene(query);
    expect([scene.device, scene.orient, scene.id]).toEqual([
      device,
      orient,
      id,
    ]);
  });

  // Empty is present: a wrong build that reads it as absent shows a picture
  // nobody asked for.
  it.each([
    ["?device=tablet", /tablet/],
    ["?device=", /DEMO/],
    ["?orient=sideways", /sideways/],
    ["?orient=", /DEMO/],
    ["?shot=nope", /nope/],
    ["?shot=", /DEMO/],
    ["?shot=drawer-shut", /drawer-shut/],
    ["?device=iphone&shot=files", /files/],
  ])("%s still throws", (query, says) => {
    expect(() => readScene(query)).toThrow(says);
  });

  it("names the whole scene when all three are given", () => {
    const scene = readScene(
      "?device=iphone&orient=portrait&shot=picker-closed",
    );
    expect(scene.shot.state).toBe("picker-closed");
  });
});

describe("a branch's own files and changes", () => {
  const pairs = BRANCH_IDS.flatMap((a, i) =>
    BRANCH_IDS.slice(i + 1).flatMap((b) =>
      projectOf(a).id === projectOf(b).id ? [[a, b] as const] : [],
    ),
  );
  const names = (id: string) =>
    filesOf(id, projectOf(id).root)
      .map((e) => `${e.kind}:${e.name}`)
      .sort();
  const baseName = (path: string) => path.split("/").pop() ?? path;
  // On screen a row shows its base name, so a stale list can only be seen when
  // each side holds a name the other lacks.
  const expectEachHasItsOwn = (a: string[], b: string[]) => {
    expect(a.filter((x) => !b.includes(x)).length).toBeGreaterThan(0);
    expect(b.filter((x) => !a.includes(x)).length).toBeGreaterThan(0);
  };
  const foldersBelow = (id: string, dir: string, depth = 0): string[] => {
    if (depth > 8) throw new Error(`${id}: ${dir} goes on for ever`);
    return filesOf(id, dir).flatMap((e) => {
      if (e.kind !== "dir") return [];
      const path = `${dir}/${e.name}`;
      return [path, ...foldersBelow(id, path, depth + 1)];
    });
  };

  it("has two projects holding two branches to tell apart", () => {
    expect(pairs).toEqual([
      ["hylla@main", "hylla@work/navigation"],
      ["hylla-mobile@main", "hylla-mobile@work/drawer"],
    ]);
  });

  it.each(BRANCH_IDS)("%s has a root listing", (id) => {
    expect(names(id).length).toBeGreaterThan(0);
  });

  it.each(BRANCH_IDS)("%s answers the same twice", (id) => {
    expect(names(id)).toEqual(names(id));
    expect(changedOf(id)).toEqual(changedOf(id));
  });

  it.each(pairs)("%s and %s list files with different names", (a, b) => {
    const root = projectOf(a).root;
    expectEachHasItsOwn(
      filesOf(a, root).map((e) => e.name),
      filesOf(b, root).map((e) => e.name),
    );
  });

  it.each(pairs)("%s and %s change files with different names", (a, b) => {
    expectEachHasItsOwn(changedOf(a).map(baseName), changedOf(b).map(baseName));
  });

  it.each(
    BRANCH_IDS,
  )("%s has something in every folder, all the way down", (id) => {
    const folders = foldersBelow(id, projectOf(id).root);
    expect(folders.length, `${id} has no folder to open`).toBeGreaterThan(0);
    for (const folder of folders) {
      expect(filesOf(id, folder).length, `${folder} is empty`).toBeGreaterThan(
        0,
      );
    }
  });
});

describe("Hylla's own board", () => {
  it("really holds the linked card, in a column it draws", () => {
    const board = BOARDS.hylla;
    expect(board, "no Hylla board").toBeDefined();
    const held = board.free_cards.find((c) => c.id === LINKED_CARD.id);
    expect(held?.title).toBe(LINKED_CARD.title);
    const column = board.columns.find((c) => c.name === held?.column);
    expect(column, "the card's column is not on the board").toBeDefined();
    expect(column?.hidden ?? false).toBe(false);
  });
});

describe("the seeded helper conversation", () => {
  const words = HELPER_MESSAGES.map((m) =>
    m.parts.flatMap((p) => (p.type === "text" ? [p.text] : [])).join(" "),
  );

  it("says in its first message that it is a demo with nothing behind it", () => {
    expect(words[0]).toMatch(/\bDEMO\b/);
    expect(words[0]).toMatch(/\bno model\b/i);
    expect(words[0]).toMatch(/\btools?\b/i);
    expect(words[0]).toMatch(/\bno box\b/i);
  });

  // The window opens scrolled to its end, so the first message is out of sight.
  it("says so again in its last message", () => {
    expect(words[words.length - 1]).toMatch(/\bDEMO\b/);
  });

  // The helper's own lines: a person's request claims nothing.
  const said = HELPER_MESSAGES.flatMap((m, i) =>
    m.role === "assistant" ? [words[i]] : [],
  );

  it("has helper lines to read", () => {
    expect(said.length).toBeGreaterThan(0);
  });

  const CLAIMS: [string, RegExp][] = [
    [
      "something finished",
      /\b(done|finished|completed|applied|saved|changed|updated|created|added|sent|filed|posted|pinned)\b/i,
    ],
    [
      "an act of its own",
      /\bI(['’]ve| have)?\s+\w*(ed|made|set|did|put|sent|wrote)\b/i,
    ],
    ["a new state", /\b(is|are)\s+now\b/i],
    [
      "something on a board",
      /\bon\s+(your|the|a|this|their)\s+([\w’'-]+\s+){0,3}board\b/i,
    ],
  ];

  it.each(CLAIMS)("claims no %s", (_what, claim) => {
    for (const line of said) expect(line).not.toMatch(claim);
  });

  it.each([
    "Done, for you only: sidebar text 13 to 15 px.",
    "Finished: sidebar text is now 15 px.",
    "That is a project setting, so I asked first.",
    "Your settings request is on the board.",
    "A settings request is on your Hylla mobile board.",
  ])("the rule would catch: %s", (line) => {
    expect(CLAIMS.some(([, claim]) => claim.test(line))).toBe(true);
  });

  it.each([
    "Open Applets in the sidebar and choose Pin to this project.",
    "Pinning only lists it here. Nothing changes until you say yes.",
  ])("the rule lets through: %s", (line) => {
    expect(CLAIMS.some(([, claim]) => claim.test(line))).toBe(false);
  });
});
