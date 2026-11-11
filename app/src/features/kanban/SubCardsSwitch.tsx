import { Checkbox } from "@/components/ui/checkbox";
import type { HyllaClient } from "@/lib/hylla";
import { useId, useRef, useState } from "react";

export function SubCardsSwitch({
  client,
  separate,
  writesOff,
  onChanged,
}: {
  client: HyllaClient;
  separate: boolean;
  writesOff: string | null;
  onChanged: () => void | Promise<void>;
}) {
  const id = useId();
  const [busy, setBusy] = useState(false);
  // Read by a second press before the first one's render lands.
  const saving = useRef(false);
  const [failure, setFailure] = useState<string | null>(null);
  return (
    <div className="flex min-w-0 flex-col">
      <label
        htmlFor={id}
        title="Also show sub-cards in their own columns"
        className="flex min-h-(--touch-target) min-w-0 cursor-pointer items-center gap-2 text-small"
      >
        <Checkbox
          id={id}
          checked={separate}
          // Busy is said, never `disabled`: a disabled button drops the
          // keyboard's focus, and the person is left nowhere.
          disabled={writesOff !== null}
          aria-disabled={busy || undefined}
          data-testid="kanban-sub-cards-separate"
          onCheckedChange={async (on) => {
            if (saving.current) return;
            saving.current = true;
            setBusy(true);
            setFailure(null);
            try {
              await client.boardSubCardsSet(on === true);
              await onChanged();
            } catch (error) {
              setFailure(
                error instanceof Error ? error.message : String(error),
              );
            } finally {
              saving.current = false;
              setBusy(false);
            }
          }}
        />
        <span className="min-w-0 truncate">
          Also show sub-cards in their own columns
        </span>
      </label>
      {failure && (
        <p role="alert" data-tone="error">
          {failure}
        </p>
      )}
      {writesOff && (
        <span className="text-small text-muted-foreground">{writesOff}</span>
      )}
    </div>
  );
}
