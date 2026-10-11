// @vitest-environment jsdom

import { FakeAttachments } from "@/features/attachments/attachmentBoundary.test-support";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHyllaClient } from "./hylla";
import { OPEN_PROJECT_EVENT, useOpenProjectSync } from "./openProject";
import { setLinkStatus } from "./remote/linkStatus";
import { useWorkingFolder } from "./workingFolder";

/**
 * The open project, as the app shell keeps it: the real hook and client, the
 * desktop's commands answered at the Tauri boundary by `FakeAttachments`,
 * which the real-app tier holds to the real commands.
 */

afterEach(() => {
  cleanup();
  clearMocks();
  useWorkingFolder.getState().set(null);
});

function desktop(fake: FakeAttachments) {
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const answer = fake.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    },
    { shouldMockEvents: true },
  );
  return createHyllaClient({ transport: { kind: "tauri" } });
}

function Shell({
  client,
  publish,
}: {
  client: ReturnType<typeof createHyllaClient>;
  publish: string | null;
}) {
  useOpenProjectSync(client, publish);
  return null;
}

describe("useOpenProjectSync", () => {
  it("the desktop opens the project of the folder it works in, and a terminal moving home keeps it", async () => {
    const fake = new FakeAttachments("/work/hylla", true, {
      noProject: ["/Users/me"],
    });
    const client = desktop(fake);
    const { rerender } = render(
      <Shell client={client} publish="/work/hylla/src" />,
    );
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/hylla"),
    );
    expect(fake.opened).toBe("/work/hylla");
    rerender(<Shell client={client} publish="/Users/me" />);
    // Refused as no project: what is open stays open.
    await new Promise((r) => setTimeout(r, 20));
    expect(useWorkingFolder.getState().folder).toBe("/work/hylla");
    expect(fake.opened).toBe("/work/hylla");
  });

  it("a terminal in a folder outside any repository never opens it as the project", async () => {
    const fake = new FakeAttachments("/work/notes", false);
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    const client = desktop(fake);
    render(<Shell client={client} publish="/work/notes" />);
    await new Promise((r) => setTimeout(r, 20));
    expect(useWorkingFolder.getState().folder).toBeNull();
    expect(fake.opened).toBeNull();
    // Refused as the desktop refuses it, so said nowhere: a terminal passing
    // through is no error.
    expect(err).not.toHaveBeenCalled();
    err.mockRestore();
  });

  // `git init` in the terminal's folder sends no event and moves no
  // terminal: the folder is offered again at the moments the open project
  // is read again, so the project opens there.
  it("a terminal's folder that becomes a repository opens as the project when the window comes back", async () => {
    const fake = new FakeAttachments("/work/notes", false);
    const client = desktop(fake);
    render(<Shell client={client} publish="/work/notes" />);
    await new Promise((r) => setTimeout(r, 20));
    expect(useWorkingFolder.getState().folder).toBeNull();
    fake.inRepo = true;
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/notes"),
    );
    expect(fake.opens).toEqual([{ dir: "/work/notes", chosen: false }]);
  });

  it("a terminal's folder that becomes a repository opens when the phone's link comes up or the window is shown", async () => {
    const fake = new FakeAttachments("/work/notes", false);
    const client = desktop(fake);
    render(<Shell client={client} publish="/work/notes" />);
    await new Promise((r) => setTimeout(r, 20));
    fake.inRepo = true;
    setLinkStatus("lost");
    act(() => setLinkStatus("live"));
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/notes"),
    );
    setLinkStatus("connecting");
    cleanup();
    useWorkingFolder.getState().set(null);
    const later = new FakeAttachments("/work/later", false);
    render(<Shell client={desktop(later)} publish="/work/later" />);
    await new Promise((r) => setTimeout(r, 20));
    later.inRepo = true;
    act(() => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/later"),
    );
  });

  // A folder that already opened is not offered again: a project the person
  // chose since stays theirs when the window comes back.
  it("a folder that opened the project is not offered again when the window comes back", async () => {
    const fake = new FakeAttachments("/work/hylla", true);
    const client = desktop(fake);
    render(<Shell client={client} publish="/work/hylla/src" />);
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/hylla"),
    );
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(fake.opens).toEqual([{ dir: "/work/hylla/src", chosen: false }]);
  });

  it("the phone starts on what the desktop has open and follows it live", async () => {
    const fake = new FakeAttachments("/work/hylla", true);
    fake.opened = "/work/hylla";
    const client = desktop(fake);
    render(<Shell client={client} publish={null} />);
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/hylla"),
    );
    await act(() => emit(OPEN_PROJECT_EVENT, { project: "/work/other" }));
    expect(useWorkingFolder.getState().folder).toBe("/work/other");
    await act(() => emit(OPEN_PROJECT_EVENT, { project: null }));
    expect(useWorkingFolder.getState().folder).toBeNull();
  });

  it("the phone reads again when its link comes up, as a read made before the desktop let it ask said nothing", async () => {
    const fake = new FakeAttachments("/work/hylla", true);
    const client = desktop(fake);
    render(<Shell client={client} publish={null} />);
    await new Promise((r) => setTimeout(r, 20));
    expect(useWorkingFolder.getState().folder).toBeNull();
    fake.opened = "/work/hylla";
    setLinkStatus("lost");
    act(() => setLinkStatus("live"));
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/hylla"),
    );
    setLinkStatus("connecting");
  });

  // Deleted in Finder while Hylla was behind it: coming back to the window
  // is when the person can next add a file, so that is when it is read.
  it("the desktop reads again when its window comes back, and a project whose folder went is closed", async () => {
    const fake = new FakeAttachments("/work/hylla", true);
    const client = desktop(fake);
    render(<Shell client={client} publish="/work/hylla" />);
    await waitFor(() =>
      expect(useWorkingFolder.getState().folder).toBe("/work/hylla"),
    );
    fake.gone = true;
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(useWorkingFolder.getState().folder).toBeNull());
  });
});
