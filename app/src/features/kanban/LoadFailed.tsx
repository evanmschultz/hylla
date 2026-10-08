import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { More } from "@/components/ui/fold-more";
import type { ReactElement } from "react";

/** What the one notice says, for whichever reads failed. */
export function loadFailedTitle(board: boolean, feed: boolean): string {
  if (board && feed)
    return "Can't load the board or its workflow runs. Trying again.";
  return board
    ? "Can't load the board. Trying again."
    : "Can't load workflow runs. Trying again.";
}

/**
 * Reads that failed, said once in plain words. The pollers keep trying, so it
 * says that too; each reason as the backend gave it is one tap away, for
 * whoever has to fix it.
 */
export function LoadFailed({
  testId,
  board,
  feed = null,
}: {
  testId: string;
  /** Why the board read failed, or null where it did not. */
  board: string | null;
  /** Why the workflow runs read failed, or null where it did not. */
  feed?: string | null;
}): ReactElement | null {
  if (board === null && feed === null) return null;
  return (
    <Alert variant="destructive" data-tone="error" data-testid={testId}>
      <AlertTitle>{loadFailedTitle(board !== null, feed !== null)}</AlertTitle>
      <AlertDescription>
        <More title="Why">
          <span className="flex flex-col gap-1 break-words">
            {board !== null ? (
              <span data-load-failed="board">Board: {board}</span>
            ) : null}
            {feed !== null ? (
              <span data-load-failed="feed">Workflow runs: {feed}</span>
            ) : null}
          </span>
        </More>
      </AlertDescription>
    </Alert>
  );
}
