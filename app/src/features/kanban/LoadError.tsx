import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import type { ReactElement } from "react";

export const BOARD_DOWN = "Board unavailable";
export const FEED_DOWN = "Workflow feed unavailable";

/**
 * A read that failed, said where the reader is: above the board, or inside an
 * open card. The pollers keep trying, so it says that too, and it clears
 * itself on the next read that lands.
 */
export function LoadError({
  testId,
  title,
  error,
}: {
  testId: string;
  title: string;
  /** Why the read failed, or null where it did not. */
  error: string | null;
}): ReactElement | null {
  if (error === null) return null;
  return (
    <Alert variant="destructive" data-tone="error" data-testid={testId}>
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>{`${error} — retrying…`}</AlertDescription>
    </Alert>
  );
}
