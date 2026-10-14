/**
 * How long a session stays in the board's recipient picker after it last
 * connected. An older session is still reached by a typed `@name`; it is only
 * left off the list.
 */

import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { HyllaClient } from "@/lib/hylla";
import { createHyllaClient } from "@/lib/hylla";
import { useEffect, useMemo, useState } from "react";
import { SettingRow } from "../components/SettingRow";

/** "1 day", "7 days". */
export function daysLabel(days: number): string {
  return days === 1 ? "1 day" : `${days} days`;
}

/** Windows offered; one set elsewhere is added so the list shows what runs. */
export const BOARD_SESSIONS_PRESETS = [1, 3, 7, 14, 30, 90] as const;

/** The row's name; a settings request on the board names it the same. */
export const BOARD_SESSIONS_TITLE = "Sessions listed for";
const TITLE = BOARD_SESSIONS_TITLE;

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type Props = {
  /** Injected in tests; the app builds its own. */
  client?: Pick<HyllaClient, "boardSessionsGet" | "boardSessionsSet">;
};

type Loaded =
  | { kind: "loading" }
  | { kind: "ready"; shownDays: number | null }
  | { kind: "failed"; message: string };

export function BoardSessionsSetting({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [loaded, setLoaded] = useState<Loaded>({ kind: "loading" });
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    client.boardSessionsGet().then(
      (shownDays) => live && setLoaded({ kind: "ready", shownDays }),
      (e: unknown) =>
        live && setLoaded({ kind: "failed", message: message(e) }),
    );
    return () => {
      live = false;
    };
  }, [client]);

  const current = loaded.kind === "ready" ? loaded.shownDays : null;
  const options =
    current === null ||
    (BOARD_SESSIONS_PRESETS as readonly number[]).includes(current)
      ? BOARD_SESSIONS_PRESETS
      : [...BOARD_SESSIONS_PRESETS, current].sort((a, b) => a - b);

  const pick = (v: string) => {
    client.boardSessionsSet(Number(v)).then(
      (shownDays) => {
        setRefused(null);
        setLoaded({ kind: "ready", shownDays });
      },
      (e: unknown) => setRefused(message(e)),
    );
  };

  return (
    <div data-testid="board-sessions" className="flex flex-col gap-2">
      <SettingRow
        title={TITLE}
        description="How long a session stays in the To list after it last connected."
      >
        <Select
          // "" keeps the select controlled and shows the placeholder.
          value={current === null ? "" : String(current)}
          onValueChange={pick}
          disabled={loaded.kind !== "ready"}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-36 text-label"
            aria-label={TITLE}
          >
            <SelectValue
              placeholder={loaded.kind === "loading" ? "Loading…" : "Not set"}
            />
          </SelectTrigger>
          <SelectContent>
            {options.map((days) => (
              <SelectItem
                key={days}
                value={String(days)}
                className="text-label"
              >
                {daysLabel(days)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {(refused !== null ||
        loaded.kind === "failed" ||
        (loaded.kind === "ready" && loaded.shownDays === null)) && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {refused !== null
            ? `Not saved. ${refused}`
            : loaded.kind === "failed"
              ? `Could not read how long sessions are listed. ${loaded.message}`
              : "Not set, so the To list cannot show sessions. Pick one."}
        </p>
      )}
    </div>
  );
}
