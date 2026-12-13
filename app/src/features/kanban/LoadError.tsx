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
/** Both reads of an open card's thread are still on their way. */
export const THREAD_WAITING = "Still waiting for the latest version";
export const THREAD_WAITING_WHY = "The board has not answered yet.";

/**
 * A reason ended once, so a sentence can follow it: a reason often brings its
 * own full stop, ! or ?, and a second stop reads as a typo.
 */
export function endSentence(reason: string): string {
  const said = reason.trimEnd();
  return /[.!?]$/.test(said) ? said : `${said}.`;
}

/**
 * A read that failed, said where the reader is: above the board, or inside an
 * open card. The pollers keep trying, so it says that too, and it clears
 * itself on the next read that lands. With `onRetry`, it offers Try again.
 * While `waiting`, nothing new can start, so it offers nothing and says it
 * still waits: a notice, not an error, when nothing failed.
 */
export function LoadError({
  testId,
  title,
  error,
  waiting = false,
  stopped = false,
  onRetry,
}: {
  testId: string;
  title: string;
  /** Why the read failed, or null where it did not. */
  error: string | null;
  waiting?: boolean;
  stopped?: boolean;
  onRetry?: () => void;
}): ReactElement | null {
  if (error === null && waiting)
    return (
      <Alert role="status" data-testid={testId} data-tone="status">
        <AlertTitle>{THREAD_WAITING}</AlertTitle>
        <AlertDescription>{THREAD_WAITING_WHY}</AlertDescription>
      </Alert>
    );
  if (error === null) return null;
  return (
    <Alert variant="destructive" data-tone="error" data-testid={testId}>
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>
        {waiting
          ? `${endSentence(error)} Still waiting for an answer.`
          : stopped
            ? `${endSentence(error)} Automatic retries stopped. Try again when you’re ready.`
            : `${error} — retrying…`}
      </AlertDescription>
      {onRetry !== undefined && !waiting && (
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
