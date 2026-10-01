import { onLinkStatus } from "@/lib/remote/linkStatus";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

/**
 * The operating system of the computer the terminals run on, as that computer
 * reports it. On the phone this crosses the link: the phone's own platform
 * says nothing about which keys the desktop's keyboard has.
 *
 * Null while unanswered and when the desktop does not answer — an older
 * desktop, or a command list that does not declare `desktop_platform` — so a
 * key that exists on one platform only is never offered on a guess.
 */
let asked: Promise<string | null> | null = null;

export function desktopPlatform(): Promise<string | null> {
  asked ??= invoke<string>("desktop_platform").then(
    (os) => (typeof os === "string" ? os : null),
    () => {
      // A link that was down must not settle the answer for the session.
      asked = null;
      return null;
    },
  );
  return asked;
}

/** Test seam: forget the answer between cases. */
export function forgetDesktopPlatform(): void {
  asked = null;
}

export function useDesktopPlatform(): string | null {
  const [os, setOs] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    const ask = () =>
      void desktopPlatform().then((answer) => {
        if (live && answer !== null) setOs(answer);
      });
    ask();
    // A desktop that did not answer may be one that was since updated or had
    // its command list changed: each new link is a new chance to hear it,
    // with the terminal still on screen.
    const off = onLinkStatus((status) => {
      if (status === "live") ask();
    });
    return () => {
      live = false;
      off();
    };
  }, []);
  return os;
}
