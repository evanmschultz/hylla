import { Button } from "@/components/ui/button";
import { hasNerdFont } from "@/lib/fonts";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useEffect, useState } from "react";

export const NERD_NOTICE_KEY = "hylla.nerdFontNotice";

function dismissed(): boolean {
  try {
    return localStorage.getItem(NERD_NOTICE_KEY) === "dismissed";
  } catch {
    return false;
  }
}

/**
 * The desktop's prompt icons come from a Nerd Font installed on that machine;
 * the app ships none, so on the phone they draw as empty boxes. Saying so is
 * the fallback until a font is bundled.
 */
export function NerdFontNotice() {
  const [show, setShow] = useState(false);

  useEffect(() => {
    if (!isPhoneBuild() || dismissed()) return;
    let live = true;
    void hasNerdFont().then((found) => {
      if (live && !found) setShow(true);
    });
    return () => {
      live = false;
    };
  }, []);

  if (!show) return null;
  return (
    <div
      role="status"
      aria-label="Prompt icons"
      data-nerd-notice
      // Out of the way while the keyboard or the keys sheet holds half the
      // screen, and on a phone held sideways (`phoneInputs.css`): what is left
      // is for the line being typed, and the notice waits, undismissed, for
      // the full screen to come back.
      className="flex items-center gap-2 border-t bg-muted/40 px-2 py-1 text-small text-muted-foreground [[data-keyboard=open]_&]:hidden [[data-terminal-keys=open]_&]:hidden"
    >
      <span className="min-w-0 flex-1">
        Prompt icons use a Nerd Font this device does not have, so they show as
        boxes.
      </span>
      <Button
        variant="ghost"
        size="touch"
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => {
          try {
            localStorage.setItem(NERD_NOTICE_KEY, "dismissed");
          } catch {
            // Storage refused: the notice still hides for this session.
          }
          setShow(false);
        }}
      >
        Dismiss
      </Button>
    </div>
  );
}
