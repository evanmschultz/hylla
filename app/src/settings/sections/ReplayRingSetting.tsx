import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  formatBytes,
  REPLAY_RING_PRESETS,
} from "@/modules/settings/replayRing";
import { setTerminalReplayRingBytes } from "@/modules/settings/store";
import { useState } from "react";
import { SettingRow } from "../components/SettingRow";

export function ReplayRingSetting() {
  const bytes = usePreferencesStore((s) => s.terminalReplayRingBytes);
  const fault = usePreferencesStore((s) => s.terminalReplayRingFault);
  const [refused, setRefused] = useState<string | null>(null);
  // A hand-edited size stays pickable, so the list never hides what runs.
  const options = (REPLAY_RING_PRESETS as readonly number[]).includes(bytes)
    ? REPLAY_RING_PRESETS
    : [...REPLAY_RING_PRESETS, bytes].sort((a, b) => a - b);
  return (
    <>
      <SettingRow
        title="Kept for reload"
        description="Output each terminal keeps, so a reload brings its screen back. New terminals only."
      >
        <Select
          value={String(bytes)}
          onValueChange={(v) => {
            setTerminalReplayRingBytes(Number(v)).then(
              () => setRefused(null),
              (e: unknown) =>
                setRefused(e instanceof Error ? e.message : String(e)),
            );
          }}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-36 text-[0.75rem]"
            aria-label="Kept for reload"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {options.map((size) => (
              <SelectItem
                key={size}
                value={String(size)}
                className="text-[0.75rem]"
              >
                {formatBytes(size)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {(fault || refused) && (
        <p
          role="alert"
          data-tone="error"
          className="flex flex-col text-[0.75rem] text-destructive"
        >
          <span>{refused ? `Not saved. ${refused}` : fault}</span>
          {!refused && (
            <span>Using {formatBytes(bytes)} until you pick one.</span>
          )}
        </p>
      )}
    </>
  );
}
