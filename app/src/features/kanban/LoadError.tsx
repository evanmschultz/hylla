import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { ReactElement } from "react";

export const BOARD_DOWN = "Board unavailable";
export const FEED_DOWN = "Workflow feed unavailable";
/** An open card's thread could not be read, and none is shown. */
export const THREAD_DOWN = "Thread unavailable";
/** An open card's thread could not be read again; the last one read shows. */
export const THREAD_OLD = "Latest thread unavailable";

/**
 * A read that failed, said where the reader is: above the board, or inside an
 * open card. The pollers keep trying, so it says that too, and it clears
 * itself on the next read that lands. With `onRetry`, it offers Try again.
 */
export function LoadError({
  testId,
  title,
  error,
  onRetry,
}: {
  testId: string;
  title: string;
  /** Why the read failed, or null where it did not. */
  error: string | null;
  onRetry?: () => void;
}): ReactElement | null {
  if (error === null) return null;
  return (
    <Alert variant="destructive" data-tone="error" data-testid={testId}>
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>{`${error} — retrying…`}</AlertDescription>
      {onRetry !== undefined && (
        <Button
          variant="outline"
          size={isPhoneBuild() ? "touch" : "sm"}
          className="mt-2 justify-self-start"
          onClick={onRetry}
        >
          Try again
        </Button>
      )}
    </Alert>
  );
}
