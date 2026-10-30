import { useDiagnosticsStore } from "@/modules/editor";
import Alert02Icon from "@hugeicons/core-free-icons/Alert02Icon";
import CancelCircleIcon from "@hugeicons/core-free-icons/CancelCircleIcon";
import { HugeiconsIcon } from "@hugeicons/react";

type Props = {
  filePath: string | null;
};

function counted(n: number, one: string): string | null {
  if (n === 0) return null;
  return `${n} ${one}${n === 1 ? "" : "s"}`;
}

/**
 * The icons and bare numbers are drawn for sight only: read aloud they are
 * "2 1". The counter is one image named by the sentence, so a screen reader
 * hears "2 errors" and never the bare numbers beside it.
 */
export function DiagnosticsBadge({ filePath }: Props) {
  const counts = useDiagnosticsStore((s) =>
    filePath ? s.byPath[filePath] : undefined,
  );
  if (!counts || (counts.errors === 0 && counts.warnings === 0)) return null;

  const spoken = [
    counted(counts.errors, "error"),
    counted(counts.warnings, "warning"),
  ]
    .filter((s) => s !== null)
    .join(", ");

  return (
    <span
      role="img"
      aria-label={spoken}
      data-testid="diagnostics-badge"
      className="hylla-pill-in flex shrink-0 cursor-default items-center gap-2 text-small tabular-nums"
    >
      {counts.errors > 0 ? (
        <span
          aria-hidden="true"
          data-testid="diagnostics-errors"
          className="flex items-center gap-0.5 text-destructive"
        >
          <HugeiconsIcon icon={CancelCircleIcon} size={11} strokeWidth={2} />
          {counts.errors}
        </span>
      ) : null}
      {counts.warnings > 0 ? (
        <span
          aria-hidden="true"
          data-testid="diagnostics-warnings"
          className="flex items-center gap-0.5 text-amber-700 dark:text-amber-400"
        >
          <HugeiconsIcon icon={Alert02Icon} size={11} strokeWidth={2} />
          {counts.warnings}
        </span>
      ) : null}
    </span>
  );
}
