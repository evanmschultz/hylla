import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { setUpdatePref } from "@/modules/settings/store";
import {
  UPDATE_APPLY,
  UPDATE_CHANNELS,
  UPDATE_MODES,
  type UpdatePrefs,
} from "@/modules/settings/updates";
import { useState } from "react";
import { SettingRow } from "../components/SettingRow";

type Row<K extends keyof UpdatePrefs> = {
  pref: K;
  title: string;
  description: string;
  options: readonly UpdatePrefs[K][];
  labels: Record<UpdatePrefs[K], string>;
};

/** Each row is checked against its own key above, then held loosely to render. */
type AnyRow = {
  pref: keyof UpdatePrefs;
  title: string;
  description: string;
  options: readonly string[];
  labels: Record<string, string>;
};

const ROWS: AnyRow[] = [
  {
    pref: "updateMode",
    title: "Get updates",
    description: "How new versions arrive.",
    options: UPDATE_MODES,
    labels: {
      auto: "Install for me",
      ask: "Ask me first",
      manual: "Only when I check",
      off: "Never check",
    },
  } satisfies Row<"updateMode">,
  {
    pref: "updateChannel",
    title: "Channel",
    description: "Which builds you get.",
    options: UPDATE_CHANNELS,
    labels: { stable: "Stable", beta: "Beta", dev: "Dev" },
  } satisfies Row<"updateChannel">,
  {
    pref: "updateApply",
    title: "Restart to update",
    description: "When the new version takes over.",
    options: UPDATE_APPLY,
    labels: {
      now: "Right away",
      on_quit: "When I quit",
      when_idle: "When no command runs",
    },
  } satisfies Row<"updateApply">,
];

export function UpdatesSettings() {
  const faults = usePreferencesStore((s) => s.updateFaults);
  const [refused, setRefused] = useState<string | null>(null);
  return (
    <div className="flex flex-col gap-2">
      <span className="text-[0.6875rem] font-medium tracking-tight text-muted-foreground">
        Updates
      </span>
      <p className="text-[0.6875rem] text-muted-foreground">
        No updater yet. Your choices are saved for it.
      </p>
      {ROWS.map((row) => (
        <UpdateRow
          key={row.pref}
          row={row}
          fault={faults[row.pref]}
          onRefused={setRefused}
        />
      ))}
      {refused && (
        <p
          role="alert"
          data-tone="error"
          className="text-[0.75rem] text-destructive"
        >
          Not saved. {refused}
        </p>
      )}
    </div>
  );
}

function UpdateRow({
  row,
  fault,
  onRefused,
}: {
  row: AnyRow;
  fault: string | undefined;
  onRefused: (why: string | null) => void;
}) {
  const value = usePreferencesStore((s) => s[row.pref]);
  return (
    <>
      <SettingRow title={row.title} description={row.description}>
        <Select
          value={value}
          onValueChange={(v) => {
            // The store is the one check; its refusal is shown, never dropped.
            setUpdatePref(row.pref, v as UpdatePrefs[typeof row.pref]).then(
              () => onRefused(null),
              (e: unknown) =>
                onRefused(e instanceof Error ? e.message : String(e)),
            );
          }}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-48 text-[0.75rem]"
            aria-label={row.title}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {row.options.map((o) => (
              <SelectItem key={o} value={o} className="text-[0.75rem]">
                {row.labels[o]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {fault && (
        <p
          role="alert"
          data-tone="error"
          className="flex flex-col text-[0.75rem] text-destructive"
        >
          <span>{fault}</span>
          <span>Using “{row.labels[value]}” until you pick one.</span>
        </p>
      )}
    </>
  );
}
