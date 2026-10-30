import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  computerWord,
  useKnownDesktopName,
} from "@/modules/terminal/lib/desktopName";
import LockIcon from "@hugeicons/core-free-icons/LockIcon";
import { HugeiconsIcon } from "@hugeicons/react";
import type * as React from "react";

type Props = {
  /** Why the last unlock, or the lock declaration, left the phone locked. */
  error: string | null;
  busy: boolean;
  onUnlock: () => void;
  /**
   * That computer removed this device. No unlock reaches it again, so the
   * screen does not offer one: it says what happened and what the unlock is
   * for now.
   */
  removed?: boolean;
};

/**
 * Drawn in place of the terminal while the phone is locked. The native gate is
 * what refuses the desktop; this screen only asks for the unlock.
 */
export function LockScreen({
  error,
  busy,
  onUnlock,
  removed = false,
}: Props): React.ReactElement {
  // A person knows their computer, not its address. Its own name comes over
  // the link, which the lock keeps shut, so the one kept from pairing is said
  // (DL-686 item 3). Right after pairing none is kept yet: the line then
  // names no computer, since any other word for it is a second name.
  const computer = useKnownDesktopName();
  return (
    <main className="flex flex-1 flex-col items-center justify-center gap-6 overflow-y-auto p-6">
      <HugeiconsIcon icon={LockIcon} size={32} aria-hidden="true" />
      <header className="flex flex-col items-center gap-1 text-center">
        <h1 className="text-page">Hylla is locked</h1>
        <p className="text-body text-muted-foreground">
          {removed
            ? computer === null
              ? "This device was removed. Unlock to pair again."
              : `${computerWord(true, computer)} removed this device. Unlock to pair again.`
            : computer === null
              ? "Unlock to reach Hylla."
              : `Unlock to reach Hylla on ${computerWord(false, computer)}.`}
        </p>
      </header>
      {error !== null ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Still locked</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}
      <Button size="touch" className="px-6" onClick={onUnlock} disabled={busy}>
        Unlock
      </Button>
    </main>
  );
}

/**
 * Painted while the app is in the background, so the app switcher's snapshot
 * holds no terminal.
 */
export function PrivacyCover(): React.ReactElement {
  return (
    <div
      data-testid="privacy-cover"
      aria-hidden="true"
      className="flex flex-1 items-center justify-center bg-background"
    >
      <HugeiconsIcon icon={LockIcon} size={32} aria-hidden="true" />
    </div>
  );
}
