/**
 * The project the desktop has open, kept as the working folder every "+"
 * saves into, on the desktop and on the paired phone alike.
 *
 * The desktop says which project it has open: the one its terminal works
 * in, as the explorer shows it. A terminal in a folder that is no project,
 * such as the home folder, leaves the open project as it was, so the phone
 * never lands on a folder Hylla would refuse. The phone follows the desktop
 * live, by the desktop's event, and either may choose a project, which
 * opens it on both.
 */

import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { type HyllaClient, HyllaClientError, isTauriRuntime } from "./hylla";
import { onLinkStatus } from "./remote/linkStatus";
import { useWorkingFolder } from "./workingFolder";

/** The event the desktop sends when its open project changes. */
export const OPEN_PROJECT_EVENT = "hylla://open-project";

/** Whether `e` says the folder given is no project Hylla saves files in. */
export function notAProject(e: unknown): boolean {
  return e instanceof HyllaClientError && e.body?.choose_project === true;
}

/**
 * Keeps the working folder on the project the desktop has open.
 *
 * `publish` is the folder this window works in, which the desktop opens the
 * project of; `null` on a phone, which only follows. A folder that is no
 * project is not published, and the open project stays as it was.
 */
export function useOpenProjectSync(
  client: HyllaClient,
  publish: string | null,
): void {
  // Bumped by every answer that says what is open now, so a first read that
  // answers late never puts back what a later answer replaced.
  const heard = useRef(0);
  const take = (project: string | null): void => {
    heard.current += 1;
    useWorkingFolder.getState().set(project);
  };
  // Read again each time the phone's link comes up and each time the app or
  // its window is brought back: a read made before the desktop let the phone
  // ask, or while the link was down, said nothing, and a change made
  // meanwhile sent no event this side could hear. A project whose folder was
  // moved or deleted meanwhile is closed by that read, which the desktop then
  // tells every window and the phone.
  const [asked, setAsked] = useState(0);
  // The folder this window works in is offered again at those same moments
  // while its last offer did not open it: a folder that became a repository
  // since (`git init`) sends no event and moves no terminal. A folder that
  // opened the project is not offered again, so a project chosen since stays.
  const unopened = useRef(false);
  const [offered, setOffered] = useState(0);
  useEffect(() => {
    const again = () => {
      setAsked((n) => n + 1);
      if (unopened.current) setOffered((n) => n + 1);
    };
    const offLink = onLinkStatus((status) => {
      if (status === "live") again();
    });
    const onShown = () => {
      if (document.visibilityState === "visible") again();
    };
    document.addEventListener("visibilitychange", onShown);
    window.addEventListener("focus", again);
    return () => {
      offLink();
      document.removeEventListener("visibilitychange", onShown);
      window.removeEventListener("focus", again);
    };
  }, []);
  // Read, then followed: what the desktop has open, even before this window
  // says where it works.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `take` only writes the store and a ref; `asked` is the trigger.
  useEffect(() => {
    let live = true;
    const before = heard.current;
    client.openProject().then(
      (project) => {
        if (live && heard.current === before) take(project);
      },
      (e: unknown) => console.error("[hylla] open project read failed:", e),
    );
    return () => {
      live = false;
    };
  }, [client, asked]);

  // Listened for once: the phone's link registers its desktop listeners
  // again on every new link (`setRemoteInvoker`).
  // biome-ignore lint/correctness/useExhaustiveDependencies: `take` only writes the store and a ref.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let live = true;
    let unlisten: (() => void) | null = null;
    listen<{ project?: string | null }>(OPEN_PROJECT_EVENT, (e) => {
      if (live) take(e.payload.project ?? null);
    }).then(
      (fn) => {
        if (live) unlisten = fn;
        else fn();
      },
      (e: unknown) => console.error("[hylla] open project listen failed:", e),
    );
    return () => {
      live = false;
      unlisten?.();
    };
  }, [client]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `take` only writes the store and a ref; `offered` is the trigger.
  useEffect(() => {
    if (publish === null) {
      unopened.current = false;
      return;
    }
    let live = true;
    client.openProjectSet(publish).then(
      (project) => {
        if (!live) return;
        unopened.current = false;
        take(project);
      },
      (e: unknown) => {
        if (!live) return;
        unopened.current = true;
        // A terminal in a folder that is no project keeps the open one.
        if (!notAProject(e)) {
          console.error("[hylla] open project publish failed:", e);
        }
      },
    );
    return () => {
      live = false;
    };
  }, [client, publish, offered]);
}
