/**
 * When a done card leaves the board for the archive, whether that raises a
 * notice, when an archived card is deleted, and how large the archive may
 * grow before a notice. Each row saves on its own.
 */

import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type {
  BoardArchiveChange,
  BoardArchiveSettings,
  HyllaClient,
} from "@/lib/hylla";
import { createHyllaClient } from "@/lib/hylla";
import { useEffect, useMemo, useState } from "react";
import { SettingRow } from "../components/SettingRow";
import { SETTING_LABELS } from "../labels";
import { daysLabel } from "./BoardSessionsSetting";

const DAYS = SETTING_LABELS.boardAutoArchiveDays;
const NOTICE = SETTING_LABELS.boardAutoArchiveNotice;
const DELETE = SETTING_LABELS.boardArchiveDeleteDays;
const SIZE = SETTING_LABELS.boardArchiveSizeNotice;

/** Ages offered for done cards; one set elsewhere is added to the list. */
export const AUTO_ARCHIVE_PRESETS = [1, 3, 7, 14, 30] as const;
/** Ages offered for archived cards, after "Never". */
export const AUTO_DELETE_PRESETS = [7, 30, 90, 365] as const;
/** Archive sizes offered, after "Off". */
export const SIZE_NOTICE_PRESETS = [100, 250, 500, 1000, 5000] as const;

/** "1 card", "500 cards". */
function cardsLabel(cards: number): string {
  return cards === 1 ? "1 card" : `${cards} cards`;
}

/** `presets`, with `current` added in order when it is not one of them. */
function withCurrent(
  presets: readonly number[],
  current: number | string | null,
): number[] {
  return typeof current === "number" && !presets.includes(current)
    ? [...presets, current].sort((a, b) => a - b)
    : [...presets];
}

/** What each row's absence stops, as the alert says it. */
const UNSET: Array<[keyof BoardArchiveSettings, string]> = [
  [
    "autoArchiveDays",
    `${DAYS} is not set, so done cards cannot be archived by age.`,
  ],
  [
    "autoArchiveNotice",
    `${NOTICE} is not set, so automatic archives cannot raise a notice.`,
  ],
  [
    "autoDeleteDays",
    `${DELETE} is not set, so archived cards cannot be cleaned up.`,
  ],
  [
    "sizeNoticeCards",
    `${SIZE} is not set, so the archive size cannot raise a notice.`,
  ],
];

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type Props = {
  /** Injected in tests; the app builds its own. */
  client?: Pick<HyllaClient, "boardArchiveGet" | "boardArchiveSet">;
};

type Loaded =
  | { kind: "loading" }
  | { kind: "ready"; rows: BoardArchiveSettings }
  | { kind: "failed"; message: string };

export function BoardArchiveSetting({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [loaded, setLoaded] = useState<Loaded>({ kind: "loading" });
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    client.boardArchiveGet().then(
      (rows) => live && setLoaded({ kind: "ready", rows }),
      (e: unknown) =>
        live && setLoaded({ kind: "failed", message: message(e) }),
    );
    return () => {
      live = false;
    };
  }, [client]);

  const rows = loaded.kind === "ready" ? loaded.rows : null;
  const ready = rows !== null;

  const save = (change: BoardArchiveChange) => {
    client.boardArchiveSet(change).then(
      (stored) => {
        setRefused(null);
        setLoaded({ kind: "ready", rows: stored });
      },
      (e: unknown) => setRefused(message(e)),
    );
  };

  const unset =
    rows === null
      ? []
      : UNSET.filter(([row]) => rows[row] === null).map(([, said]) => said);
  const problem =
    refused !== null
      ? `Not saved. ${refused}`
      : loaded.kind === "failed"
        ? `Could not read the archive settings. ${loaded.message}`
        : unset.length > 0
          ? `${unset.join(" ")} Pick one.`
          : null;

  const days = rows?.autoArchiveDays ?? null;
  const keep = rows?.autoDeleteDays ?? null;
  const size = rows?.sizeNoticeCards ?? null;
  const placeholder = loaded.kind === "loading" ? "Loading…" : "Not set";

  return (
    <div data-testid="board-archive-setting" className="flex flex-col gap-2">
      <SettingRow
        title={DAYS}
        description="How long a card stays in Done before it moves to the archive."
      >
        <Select
          // "" keeps the select controlled and shows the placeholder.
          value={days === null ? "" : String(days)}
          onValueChange={(v) => save({ autoArchiveDays: Number(v) })}
          disabled={!ready}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-36 text-label"
            aria-label={DAYS}
          >
            <SelectValue placeholder={placeholder} />
          </SelectTrigger>
          <SelectContent>
            {withCurrent(AUTO_ARCHIVE_PRESETS, days).map((d) => (
              <SelectItem key={d} value={String(d)} className="text-label">
                {daysLabel(d)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <SettingRow
        title={NOTICE}
        description="Raises a card in Waiting on you for each automatic archive."
      >
        <Switch
          aria-label={NOTICE}
          checked={rows?.autoArchiveNotice ?? false}
          disabled={!ready}
          onCheckedChange={(on) => save({ autoArchiveNotice: on })}
        />
      </SettingRow>
      <SettingRow
        title={DELETE}
        description="How long an archived card is kept before it is deleted."
      >
        <Select
          value={keep === null ? "" : String(keep)}
          onValueChange={(v) =>
            save({ autoDeleteDays: v === "never" ? "never" : Number(v) })
          }
          disabled={!ready}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-36 text-label"
            aria-label={DELETE}
          >
            <SelectValue placeholder={placeholder} />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="never" className="text-label">
              Never
            </SelectItem>
            {withCurrent(AUTO_DELETE_PRESETS, keep).map((d) => (
              <SelectItem key={d} value={String(d)} className="text-label">
                {daysLabel(d)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <SettingRow
        title={SIZE}
        description="Raises a card once the archive holds this many cards."
      >
        <Select
          value={size === null ? "" : String(size)}
          onValueChange={(v) =>
            save({ sizeNoticeCards: v === "off" ? "off" : Number(v) })
          }
          disabled={!ready}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-36 text-label"
            aria-label={SIZE}
          >
            <SelectValue placeholder={placeholder} />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="off" className="text-label">
              Off
            </SelectItem>
            {withCurrent(SIZE_NOTICE_PRESETS, size).map((c) => (
              <SelectItem key={c} value={String(c)} className="text-label">
                {cardsLabel(c)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {problem !== null && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {problem}
        </p>
      )}
    </div>
  );
}
