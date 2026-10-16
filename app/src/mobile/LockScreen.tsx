import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { LockIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type * as React from "react";

type Props = {
  host: string;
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
  host,
  error,
  busy,
  onUnlock,
  removed = false,
}: Props): React.ReactElement {
  return (
    <main className="flex flex-1 flex-col items-center justify-center gap-6 overflow-y-auto p-6">
      <HugeiconsIcon icon={LockIcon} size={32} aria-hidden="true" />
      <header className="flex flex-col items-center gap-1 text-center">
        <h1 className="text-page">Hylla is locked</h1>
        {removed ? (
          <p className="text-body text-muted-foreground">
            The computer at <span className="font-mono">{host}</span> removed
            this device. Unlock to pair again.
          </p>
        ) : (
          // A person knows their computer, not its address; the computer's
          // own name comes over the link, which the lock keeps shut.
          <p className="text-body text-muted-foreground">
            Unlock to reach Hylla on your computer.
          </p>
        )}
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
