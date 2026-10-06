import { Button } from "@/components/ui/button";

/**
 * Something the terminal could not do, drawn over its bottom edge so the grid
 * keeps its size. Stays until dismissed or until the cause goes away.
 */
export function TerminalAlert({
  testId,
  title,
  what,
  reason,
  onDismiss,
}: {
  testId: string;
  title: string;
  what: string;
  reason: string;
  onDismiss: () => void;
}) {
  return (
    <div
      role="alert"
      data-tone="error"
      data-testid={testId}
      className="flex items-start gap-2 rounded-md border border-destructive/50 bg-background px-3 py-2 text-sm shadow-md"
    >
      <div className="min-w-0 flex-1">
        <p className="font-medium text-destructive">{title}</p>
        <p>{what}</p>
        <p className="break-words text-muted-foreground">Reason: {reason}</p>
      </div>
      <Button
        variant="ghost"
        size="sm"
        onMouseDown={(e) => e.preventDefault()}
        onClick={onDismiss}
      >
        Dismiss
      </Button>
    </div>
  );
}
