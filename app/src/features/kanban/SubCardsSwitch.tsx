import { Checkbox } from "@/components/ui/checkbox";
import type { HyllaClient } from "@/lib/hylla";
import { useId, useState } from "react";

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
  const [failure, setFailure] = useState<string | null>(null);
  return (
    <div className="flex min-w-0 flex-col">
      <label
        htmlFor={id}
        className="flex min-h-(--touch-target) cursor-pointer items-center gap-2 text-small"
      >
        <Checkbox
          id={id}
          checked={separate}
          disabled={busy || writesOff !== null}
          data-testid="kanban-sub-cards-separate"
          onCheckedChange={async (on) => {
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
              setBusy(false);
            }
          }}
        />
        Also show sub-cards in their own columns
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
