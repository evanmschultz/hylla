// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  alerts,
  BRANCH_IDS,
  boot,
  endTest,
  FULL,
  noticeShowing,
  quiet,
  stubPage,
} from "./boot.test-support";
import { changedOf, filesOf, projectOf } from "./fixture";

vi.mock("react-dom/client", async (original) =>
  (await import("./boot.test-support")).recordRoots(
    await original<typeof import("react-dom/client")>(),
  ),
);
vi.mock("@tanstack/react-virtual", async () => {
  return (await import("./boot.test-support")).allRows;
});

beforeEach(() => void stubPage());
afterEach(endTest);

type GitStatus = {
  branch: string;
  repoRoot: string;
  changedFiles: { path: string }[];
};

/**
 * What the real panels ask, answered by the real `ipc.ts`, for every branch:
 * the panels only draw what these say.
 */
const show = async (id: string) => {
  // At rest first: a render still to come would put the page's own selection
  // back under these questions.
  await quiet();
  const ipc = await import("./ipc");
  ipc.showSelection(id);
  return projectOf(id).root;
};

describe("the desktop's answers follow the selected branch", () => {
  it.each(BRANCH_IDS)("%s: its files, its root a folder", async (id) => {
    await boot(`${FULL}baseline`);
    const root = await show(id);
    const listed = await invoke<{ name: string; kind: string }[]>(
      "fs_read_dir",
      { path: root },
    );
    const want = filesOf(id, root);
    expect(want.length).toBeGreaterThan(0);
    expect(listed.map((e) => `${e.kind}:${e.name}`).sort()).toEqual(
      want.map((e) => `${e.kind}:${e.name}`).sort(),
    );
    expect(await invoke("fs_stat", { path: root })).toMatchObject({
      is_dir: true,
    });
  });

  it.each(BRANCH_IDS)("%s: its changes on its branch", async (id) => {
    await boot(`${FULL}baseline`);
    const root = await show(id);
    const branch = id.split("@")[1];
    const status = await invoke<GitStatus>("git_status", { repoRoot: root });
    expect(status.branch).toBe(branch);
    expect(status.changedFiles.map((f) => f.path).sort()).toEqual(
      [...changedOf(id)].sort(),
    );
    const panel = await invoke<{
      repo: { branch: string };
      status: GitStatus;
    }>("git_panel_snapshot", { path: root });
    expect(panel.repo.branch).toBe(branch);
    expect(panel.status.changedFiles.map((f) => f.path).sort()).toEqual(
      [...changedOf(id)].sort(),
    );
  });

  it.each(BRANCH_IDS)("%s: a file is not a folder, a folder is", async (id) => {
    await boot(`${FULL}baseline`);
    const root = await show(id);
    const entries = filesOf(id, root);
    const file = entries.find((e) => e.kind === "file");
    const folder = entries.find((e) => e.kind === "dir");
    if (!file || !folder) throw new Error(`${id} needs a file and a folder`);
    expect(
      await invoke("fs_stat", { path: `${root}/${file.name}` }),
    ).toMatchObject({ is_dir: false });
    await show(id);
    expect(
      await invoke("fs_stat", { path: `${root}/${folder.name}` }),
    ).toMatchObject({ is_dir: true });
  });

  // Both targets hold one branch, so the root alone names what they should say.
  it.each([
    ["book@main", "hylla-mobile@work/drawer"],
    ["bage@main", "book@main"],
  ])("git_status of %s answers for it while %s is selected", async (asked, selected) => {
    await boot(`${FULL}baseline`);
    await show(selected);
    const root = projectOf(asked).root;
    const status = await invoke<GitStatus>("git_status", { repoRoot: root });
    expect(status.repoRoot).toBe(root);
    expect(status.branch).toBe("main");
    expect(status.changedFiles.map((f) => f.path).sort()).toEqual(
      [...changedOf(asked)].sort(),
    );
  });
});

describe("what the fixture does not hold", () => {
  it.each<[string, unknown]>([
    ["plugin:path|resolve_directory", "/Users/demo"],
    ["remote_connections", []],
    ["remote_paused", false],
    ["remote_link_fault", null],
    ["remote_pair_requests", []],
    ["theme_authority_snapshot", null],
  ])("%s has its own answer, and is not counted as a gap", async (cmd, answer) => {
    await boot(`${FULL}baseline`);
    expect(await invoke(cmd, {})).toEqual(answer);
    const gaps = (window as unknown as { __demoUnknown: string[] })
      .__demoUnknown;
    expect(gaps).not.toContain(cmd);
  });

  it("a product write it does not know raises the notice and never rejects", async () => {
    await boot(`${FULL}baseline`);
    await quiet();
    expect(noticeShowing()).toBe(false);
    // Awaited bare: a rejection fails the test here, as it would stay on the page.
    await invoke("git_stage", { repoRoot: "/Users/demo", paths: ["a.ts"] });
    await waitFor(() => expect(noticeShowing()).toBe(true), { timeout: 2000 });
    expect(alerts()).toEqual([]);
  });

  it("the sub-cards view switch is told no and keeps the view as it is", async () => {
    await boot(`${FULL}baseline`);
    await quiet();
    await expect(
      invoke("hylla_board_sub_cards", { request: { separate: true } }),
    ).resolves.toEqual({ separate: false });
    await waitFor(() => expect(noticeShowing()).toBe(true), { timeout: 2000 });
    expect(alerts()).toEqual([]);
  });

  it.each([
    "hylla_board_archived_lane",
    "fs_search",
  ])("%s is refused in words, so its caller never reads an empty answer", async (cmd) => {
    await boot(`${FULL}baseline`);
    await quiet();
    await expect(invoke(cmd, {})).rejects.toThrow(/not in this demo/i);
    await waitFor(() => expect(noticeShowing()).toBe(true), {
      timeout: 2000,
    });
  });

  it.each([
    "open_settings_window",
    "plugin:opener|reveal_item_in_dir",
  ])("%s says it is not in this demo", async (cmd) => {
    await boot(`${FULL}baseline`);
    await quiet();
    await invoke(cmd, {});
    await waitFor(() => expect(noticeShowing()).toBe(true), {
      timeout: 2000,
    });
  });

  it("a card write is refused in words and also raises the notice", async () => {
    await boot(`${FULL}baseline`);
    await quiet();
    await expect(invoke("hylla_card_create", {})).rejects.toThrow(
      /not in this demo/i,
    );
    await waitFor(() => expect(noticeShowing()).toBe(true), { timeout: 2000 });
  });

  it.each(
    BRANCH_IDS,
  )("%s has nothing to push or pull, so no panel can claim a push", async (branch) => {
    await boot(`${FULL}baseline`);
    await show(branch);
    const status = await invoke<{ ahead: number; behind: number }>(
      "git_status",
      {
        repoRoot: projectOf(branch).root,
      },
    );
    expect([status.ahead, status.behind]).toEqual([0, 0]);
  });

  it.each(
    BRANCH_IDS,
  )("%s lists its project's branches, itself as the head", async (branch) => {
    await boot(`${FULL}baseline`);
    await show(branch);
    const { branches } = await invoke<{
      branches: { name: string; isHead: boolean }[];
    }>("git_list_branches", { repoRoot: projectOf(branch).root });
    expect(branches.map((b) => b.name)).toContain(branch.split("@")[1]);
    expect(branches.filter((b) => b.isHead).map((b) => b.name)).toEqual([
      branch.split("@")[1],
    ]);
  });
});
