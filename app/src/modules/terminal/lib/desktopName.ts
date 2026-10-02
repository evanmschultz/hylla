import { onLinkStatus } from "@/lib/remote/linkStatus";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

/**
 * The name of the computer the terminals run on, as that computer reports it.
 * A terminal never runs on the phone, so every terminal is listed under this.
 *
 * Null while unanswered and when the computer does not answer — an older
 * build, or a command list that does not declare `desktop_name` — so a name is
 * never made up for it.
 */
let asked: Promise<string | null> | null = null;

export function desktopName(): Promise<string | null> {
  asked ??= invoke<string>("desktop_name").then(
    (name) =>
      typeof name === "string" && name.trim() !== "" ? name.trim() : null,
    () => {
      // A link that was down must not settle the answer for the session.
      asked = null;
      return null;
    },
  );
  return asked;
}

/** Test seam: forget the answer between cases. */
export function forgetDesktopName(): void {
  asked = null;
}

export function useDesktopName(): string | null {
  const [name, setName] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    const ask = () =>
      void desktopName().then((answer) => {
        if (live && answer !== null) setName(answer);
      });
    ask();
    // Each new link is a new chance to hear it: the computer may have been
    // updated, or its command list changed, since it last stayed silent.
    const off = onLinkStatus((status) => {
      if (status === "live") ask();
    });
    return () => {
      live = false;
      off();
    };
  }, []);
  return name;
}

/** Where a terminal runs, in the words every list uses. */
export function runsOn(computer: string | null): string {
  return computer === null ? "on the paired computer" : `on ${computer}`;
}
