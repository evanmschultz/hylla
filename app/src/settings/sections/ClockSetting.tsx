import { usePreferencesStore } from "@/modules/settings/preferences";
import { setClockFormat } from "@/modules/settings/store";
import { useId, useState } from "react";
import { SettingRow } from "../components/SettingRow";

export function ClockSetting() {
  const id = useId();
  const clock = usePreferencesStore((s) => s.clockFormat);
  const [error, setError] = useState<string | null>(null);
  return (
    <div>
      <SettingRow
        title="Clock"
        description="Card and comment times, in your zone."
      >
        <select
          id={id}
          aria-label="Clock"
          value={clock}
          className="min-h-(--touch-target) rounded-md border bg-background px-2 text-body"
          onChange={(e) => {
            setError(null);
            void setClockFormat(e.target.value === "12" ? "12" : "24").catch(
              (e: unknown) => {
                setError(e instanceof Error ? e.message : String(e));
              },
            );
          }}
        >
          <option value="24">24-hour (14:05)</option>
          <option value="12">12-hour (2:05 PM)</option>
        </select>
      </SettingRow>
      {error !== null && (
        <p role="alert" className="text-small text-destructive">
          Could not save the clock: {error}
        </p>
      )}
    </div>
  );
}
