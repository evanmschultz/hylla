/**
 * The largest file a board card may point at. The desktop checks every
 * attached file's size against it before reading a byte, so it is the one
 * number the "too large" message tells the reader to change.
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
import { formatBytes } from "@/modules/settings/replayRing";
import { useEffect, useMemo, useState } from "react";
import { SettingRow } from "../components/SettingRow";

const MB = 1024 * 1024;

/** Sizes offered; a size set elsewhere is added so the list shows what runs. */
export const ATTACHMENT_LIMIT_PRESETS = [
  1 * MB,
  5 * MB,
  25 * MB,
  100 * MB,
  500 * MB,
] as const;

/** The row's name; a settings request on the board names it the same. */
export const ATTACHMENT_LIMIT_TITLE = "Largest attachment";
const TITLE = ATTACHMENT_LIMIT_TITLE;

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type Props = {
  /** Injected in tests; the app builds its own. */
  client?: Pick<HyllaClient, "attachmentLimitsGet" | "attachmentLimitsSet">;
};

type Loaded =
  | { kind: "loading" }
  | { kind: "ready"; maxBytes: number | null }
  | { kind: "failed"; message: string };

export function AttachmentLimitSetting({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [loaded, setLoaded] = useState<Loaded>({ kind: "loading" });
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    client.attachmentLimitsGet().then(
      (maxBytes) => live && setLoaded({ kind: "ready", maxBytes }),
      (e: unknown) =>
        live && setLoaded({ kind: "failed", message: message(e) }),
    );
    return () => {
      live = false;
    };
  }, [client]);

  const current = loaded.kind === "ready" ? loaded.maxBytes : null;
  const options =
    current === null ||
    (ATTACHMENT_LIMIT_PRESETS as readonly number[]).includes(current)
      ? ATTACHMENT_LIMIT_PRESETS
      : [...ATTACHMENT_LIMIT_PRESETS, current].sort((a, b) => a - b);

  const pick = (v: string) => {
    client.attachmentLimitsSet(Number(v)).then(
      (maxBytes) => {
        setRefused(null);
        setLoaded({ kind: "ready", maxBytes });
      },
      (e: unknown) => setRefused(message(e)),
    );
  };

  return (
    <div data-testid="attachment-limit" className="flex flex-col gap-2">
      <SettingRow title={TITLE} description="Biggest file a card can attach.">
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
            {options.map((size) => (
              <SelectItem
                key={size}
                value={String(size)}
                className="text-label"
              >
                {formatBytes(size)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {(refused !== null ||
        loaded.kind === "failed" ||
        (loaded.kind === "ready" && loaded.maxBytes === null)) && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {refused !== null
            ? `Not saved. ${refused}`
            : loaded.kind === "failed"
              ? `Could not read the attachment limit. ${loaded.message}`
              : "No limit is set, so no file can be attached. Pick one."}
        </p>
      )}
    </div>
  );
}
