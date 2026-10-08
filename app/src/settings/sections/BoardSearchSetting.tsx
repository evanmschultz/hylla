/**
 * Whether the board can be searched by meaning, and with which model. On, it
 * sends each card's text to that model, so it is the person's choice, made
 * here and never by Hylla. The desktop holds the one set of rules: a value it
 * refuses is said in the person's words, the box at fault is marked, and
 * nothing is saved.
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
  BoardSearchSettings,
  HyllaClient,
  ModelSettingWire,
} from "@/lib/hylla";
import { createHyllaClient } from "@/lib/hylla";
import {
  boardSearchRefusal,
  boardSearchWords,
  type PlainWords,
} from "@/lib/hylla/boardSearchWords";
import { useEffect, useId, useMemo, useState } from "react";
import { SettingRow } from "../components/SettingRow";

const ON = "Search by meaning";
const MODEL = "Meaning model";
const CLOSENESS = "Closeness needed";

/** Which box a refusal is about, so only that one is marked wrong. */
type Fault = "closeness" | "model" | null;

function faultOf(e: unknown): Fault {
  const refusal = boardSearchRefusal(e);
  if (refusal?.kind === "model") return "model";
  if (refusal?.kind !== "setting") return null;
  if (refusal.field === "similarity_threshold") return "closeness";
  if (refusal.field === "embedding_model") return "model";
  return null;
}

type Props = {
  /** Injected in tests; the app builds its own. */
  client?: Pick<
    HyllaClient,
    "boardSearchSettingsGet" | "boardSearchSettingsSet" | "modelSettingsList"
  >;
};

type Loaded =
  | { kind: "loading" }
  | {
      kind: "ready";
      settings: BoardSearchSettings | null;
      models: ModelSettingWire[];
    }
  | { kind: "failed"; words: PlainWords };

/** The closeness as the box shows it; blank when none is set. */
function shown(settings: BoardSearchSettings | null): string {
  const t = settings?.similarity_threshold;
  return t === undefined ? "" : String(t);
}

export function BoardSearchSetting({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [loaded, setLoaded] = useState<Loaded>({ kind: "loading" });
  // What was refused, and which box it was about.
  const [refused, setRefused] = useState<{
    words: PlainWords;
    fault: Fault;
  } | null>(null);
  const [saving, setSaving] = useState(false);
  const [closeness, setCloseness] = useState("");
  const problemId = useId();

  useEffect(() => {
    let live = true;
    Promise.all([
      client.boardSearchSettingsGet(),
      client.modelSettingsList(),
    ]).then(
      ([settings, models]) => {
        if (!live) return;
        setLoaded({ kind: "ready", settings, models });
        setCloseness(shown(settings));
      },
      (e: unknown) =>
        live && setLoaded({ kind: "failed", words: boardSearchWords(e) }),
    );
    return () => {
      live = false;
    };
  }, [client]);

  const settings = loaded.kind === "ready" ? loaded.settings : null;
  // A model that can embed says how wide its vectors are; the one in use is
  // listed whatever it says, so the list shows what runs.
  const models =
    loaded.kind === "ready"
      ? loaded.models.filter(
          (m) =>
            m.setting.embedding_dim !== undefined ||
            m.algo_id === settings?.embedding_model,
        )
      : [];

  const save = (next: BoardSearchSettings) => {
    if (loaded.kind !== "ready") return;
    setSaving(true);
    client.boardSearchSettingsSet(next).then(
      (stored) => {
        setSaving(false);
        setRefused(null);
        setLoaded({ ...loaded, settings: stored });
        setCloseness(shown(stored));
      },
      (e: unknown) => {
        setSaving(false);
        setRefused({ words: boardSearchWords(e), fault: faultOf(e) });
        setCloseness(shown(loaded.settings));
      },
    );
  };

  const commitCloseness = () => {
    if (settings === null) return;
    const text = closeness.trim();
    if (text === shown(settings)) {
      // Back to what is stored: nothing to save, and nothing wrong now.
      setCloseness(text);
      setRefused(null);
      return;
    }
    if (text === "") {
      const { similarity_threshold: _, ...rest } = settings;
      save(rest);
      return;
    }
    const value = Number(text);
    if (!Number.isFinite(value)) {
      setRefused({
        words: {
          said: `Not a number: "${text}". Write one from -1 to 1.`,
          detail: null,
        },
        fault: "closeness",
      });
      return;
    }
    save({ ...settings, similarity_threshold: value });
  };

  const ready = loaded.kind === "ready" && settings !== null && !saving;
  const problem: PlainWords | null =
    refused !== null
      ? { ...refused.words, said: `Not saved. ${refused.words.said}` }
      : loaded.kind === "failed"
        ? {
            ...loaded.words,
            said: `Could not read how the board is searched. ${loaded.words.said}`,
          }
        : loaded.kind === "ready" && settings === null
          ? {
              said: "Board search is not set up, so the board finds cards by their words alone. Restart Hylla to set it up.",
              detail: null,
            }
          : null;

  return (
    <div data-testid="board-search-setting" className="flex flex-col gap-2">
      <SettingRow
        title={ON}
        description="Finds cards by what they mean, not only their words. When on, each card's text goes to the meaning model."
      >
        <Switch
          aria-label={ON}
          aria-describedby={problem === null ? undefined : problemId}
          data-testid="board-search-meaning"
          checked={settings?.embeddings ?? false}
          disabled={!ready}
          onCheckedChange={(on) =>
            settings !== null && save({ ...settings, embeddings: on })
          }
        />
      </SettingRow>
      <SettingRow
        title={MODEL}
        description={
          loaded.kind === "ready" && models.length === 0
            ? "No model that reads meaning is set up. Add one under Models, with its embedding size."
            : "The model that reads each card for its meaning."
        }
      >
        <Select
          // "" keeps the select controlled and shows the placeholder.
          value={settings?.embedding_model ?? ""}
          onValueChange={(id) =>
            settings !== null && save({ ...settings, embedding_model: id })
          }
          disabled={!ready || models.length === 0}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-48 text-[0.75rem]"
            aria-label={MODEL}
            aria-invalid={refused?.fault === "model" ? true : undefined}
            aria-describedby={problem === null ? undefined : problemId}
            data-testid="board-search-model"
          >
            <SelectValue
              placeholder={loaded.kind === "loading" ? "Loading…" : "None"}
            />
          </SelectTrigger>
          <SelectContent>
            {models.map((m) => (
              <SelectItem
                key={m.algo_id}
                value={m.algo_id}
                className="text-[0.75rem]"
              >
                {m.algo_id}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <SettingRow
        title={CLOSENESS}
        description="How near in meaning a card must be, from -1 to 1. Higher finds fewer cards. Each model scores on its own scale."
      >
        <input
          type="text"
          inputMode="decimal"
          aria-label={CLOSENESS}
          aria-invalid={refused?.fault === "closeness" ? true : undefined}
          aria-describedby={problem === null ? undefined : problemId}
          data-testid="board-search-closeness"
          value={closeness}
          placeholder="Not set"
          disabled={!ready}
          onChange={(e) => setCloseness(e.target.value)}
          onBlur={commitCloseness}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
          className="h-8 w-24 rounded-md border border-border bg-background px-2.5 text-[0.75rem] outline-none focus:border-foreground/40 focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50 aria-invalid:border-destructive"
        />
      </SettingRow>
      {problem !== null && (
        <div
          role="alert"
          data-tone="error"
          className="flex flex-col gap-1 text-[0.75rem] text-destructive [overflow-wrap:anywhere]"
        >
          <p id={problemId}>{problem.said}</p>
          {problem.detail !== null && (
            <details>
              <summary className="cursor-pointer py-1 focus-visible:outline-2 focus-visible:outline-ring">
                What Hylla said
              </summary>
              <p>{problem.detail}</p>
            </details>
          )}
        </div>
      )}
    </div>
  );
}
