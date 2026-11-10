import { Button } from "@/components/ui/button";
import { createHyllaClient } from "@/lib/hylla";
import type {
  BoardDeliverySettings,
  HyllaClient,
  KanbanColumn,
} from "@/lib/hylla";
import { useEffect, useId, useMemo, useState } from "react";
import { SettingRow } from "../components/SettingRow";
import { SETTING_LABELS } from "../labels";

const STATES = ["active", "archived", "waiting"] as const;
const words = {
  active: "Active",
  archived: "Archived",
  waiting: "Waiting for an answer",
};
type Props = {
  client?: Pick<
    HyllaClient,
    "boardDeliverySettingsGet" | "boardDeliverySettingsSet" | "boardColumns"
  >;
};

export function BoardDeliverySetting({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const hint = useId();
  const [value, setValue] = useState<BoardDeliverySettings | null>(null);
  const [columns, setColumns] = useState<KanbanColumn[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    let live = true;
    // Only the column names are needed here, so no card is read: a whole
    // board read on a large board would make this section slow to open.
    Promise.all([
      client.boardDeliverySettingsGet(),
      client.boardColumns(),
    ]).then(
      ([settings, declared]) => {
        if (!live) return;
        setValue(settings);
        setColumns(declared);
        setLoaded(true);
      },
      (cause: unknown) => {
        if (!live) return;
        setError(String(cause instanceof Error ? cause.message : cause));
        setLoaded(true);
      },
    );
    return () => {
      live = false;
    };
  }, [client]);
  const toggle = (field: "skip_states" | "skip_columns", name: string) => {
    if (!value) return;
    const current: readonly string[] = value[field];
    const next = current.includes(name)
      ? current.filter((item) => item !== name)
      : [...current, name];
    setValue({ ...value, [field]: next });
    setSaved(false);
  };
  const save = async () => {
    if (!value) return;
    setSaving(true);
    setError(null);
    try {
      setValue(await client.boardDeliverySettingsSet(value));
      setSaved(true);
    } catch (cause) {
      setError(
        `Could not confirm the save. Reopen this section to check the stored policy before trying again. ${cause instanceof Error ? cause.message : String(cause)}`,
      );
    } finally {
      setSaving(false);
    }
  };
  return (
    <div className="flex flex-col gap-2" data-testid="board-delivery">
      <SettingRow
        title="Board delivery"
        description="Cards excluded from agent delivery."
      >
        <Button disabled={!value || saving} onClick={save}>
          {saving ? "Saving…" : "Save delivery"}
        </Button>
      </SettingRow>
      <p id={hint} className="text-body text-muted-foreground">
        A match in either group stops delivery. No acknowledgement is needed.
        Unreceived items return when the card no longer matches.
      </p>
      {!loaded && <p role="status">Loading delivery settings…</p>}
      {loaded && !value && !error && (
        <div className="flex flex-col gap-2">
          <p role="alert" data-tone="error">
            Board delivery is not declared. Choose a policy before delivery can
            run.
          </p>
          <Button
            onClick={() => setValue({ skip_states: [], skip_columns: [] })}
          >
            Declare a delivery policy
          </Button>
        </div>
      )}
      <fieldset
        disabled={!value || saving}
        aria-describedby={hint}
        className="flex flex-col gap-2"
      >
        <legend className="text-body">
          {SETTING_LABELS.boardDeliveryStates}
        </legend>
        {STATES.map((state) => (
          <label
            key={state}
            className="flex min-h-11 items-center gap-3 text-body"
          >
            <input
              type="checkbox"
              checked={value?.skip_states.includes(state) ?? false}
              onChange={() => toggle("skip_states", state)}
            />
            {words[state]}
          </label>
        ))}
      </fieldset>
      <fieldset
        disabled={!value || saving}
        aria-describedby={hint}
        className="flex flex-col gap-2"
      >
        <legend className="text-body">
          {SETTING_LABELS.boardDeliveryColumns}
        </legend>
        {columns.map((column) => (
          <label
            key={column.name}
            className="flex min-h-11 items-center gap-3 text-body"
          >
            <input
              type="checkbox"
              checked={value?.skip_columns.includes(column.name) ?? false}
              onChange={() => toggle("skip_columns", column.name)}
            />
            {column.label ?? column.name}
          </label>
        ))}
      </fieldset>
      {error && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {error}
        </p>
      )}
      {saved && <p role="status">Delivery settings saved.</p>}
    </div>
  );
}
