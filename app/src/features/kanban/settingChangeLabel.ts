/**
 * One line of a settings request in the person's words: the name the
 * Settings window gives the setting, where it lives there, and its values as
 * that row shows them. A setting the Settings window has no row for is named
 * from its own key, in plain words, never left as a raw path.
 */

import type { KanbanSettingChange } from "@/lib/hylla";
import { formatBytes } from "@/modules/settings/replayRing";
import { SETTING_LABELS, daysLabel } from "@/settings/labels";
import { TAB_LABELS } from "@/settings/settingsIndex";

/** A change as the person reads it. */
export type ChangeLabel = {
  /** The setting's name. */
  name: string;
  /** Where it lives in Settings, e.g. "Settings › Board"; null if nowhere. */
  where: string | null;
  /** The value now, in the row's own words; null where not set. */
  from: string | null;
  /** The value it becomes; null where removed. */
  to: string | null;
};

type Known = {
  name: string;
  where: string | null;
  value?: (raw: string) => string;
};

function inSettings(tab: keyof typeof TAB_LABELS): string {
  return `Settings › ${TAB_LABELS[tab]}`;
}

function onOff(raw: string): string {
  if (raw === "true") return "On";
  if (raw === "false") return "Off";
  return raw;
}

function bytes(raw: string): string {
  const n = Number(raw);
  return Number.isFinite(n) && raw.trim() !== "" ? formatBytes(n) : raw;
}

function days(raw: string): string {
  const n = Number(raw);
  return Number.isInteger(n) && raw.trim() !== "" ? daysLabel(n) : raw;
}

/** Settings the Settings window shows, by `settings` key, then by field. */
const KNOWN: Record<string, Record<string, Known>> = {
  "board.attachment_limits": {
    "value.max_bytes": {
      name: SETTING_LABELS.attachmentLimit,
      where: inSettings("board"),
      value: bytes,
    },
  },
  "board.sessions": {
    "value.shown_days": {
      name: SETTING_LABELS.boardSessions,
      where: inSettings("board"),
      value: days,
    },
  },
  "board.search": {
    "value.embeddings": {
      name: SETTING_LABELS.boardSearchOn,
      where: inSettings("board"),
      value: onOff,
    },
    "value.embedding_model": {
      name: SETTING_LABELS.boardSearchModel,
      where: inSettings("board"),
    },
    "value.similarity_threshold": {
      name: SETTING_LABELS.boardSearchCloseness,
      where: inSettings("board"),
    },
    "value.keyword_weight": {
      name: "Weight of words in mixed search",
      where: inSettings("board"),
    },
    "value.vector_weight": {
      name: "Weight of meaning in mixed search",
      where: inSettings("board"),
    },
  },
};

/** Tables whose rows the Settings window lists on one tab. */
const TABLE_TABS: Record<string, keyof typeof TAB_LABELS> = {
  harness_profiles: "harness",
  prompt_templates: "prompts",
  prompt_profiles: "prompts",
};

/** Words from an identifier: "board.claim_policy" → "Board claim policy". */
function plain(id: string): string {
  const words = id
    .replace(/^value\.?/, "")
    .split(/[._\s]+/)
    .filter(Boolean)
    .join(" ");
  return words === "" ? "" : words.charAt(0).toUpperCase() + words.slice(1);
}

/** The person's words for one change. */
export function labelChange(change: KanbanSettingChange): ChangeLabel {
  const [table = "", ...key] = change.setting.split(" · ");
  const id = key.join(" · ");
  const field = change.field;
  if (table === "settings") {
    const known = KNOWN[id]?.[field];
    if (known) {
      const shown = (v: string | null) =>
        v === null ? null : known.value ? known.value(v) : v;
      return {
        name: known.name,
        where: known.where,
        from: shown(change.from),
        to: shown(change.to),
      };
    }
    if (id.startsWith("models.")) {
      const part = plain(field);
      return {
        name: `Model ${id.slice("models.".length)}${part ? `: ${part.toLowerCase()}` : ""}`,
        where: inSettings("models"),
        from: change.from,
        to: change.to,
      };
    }
    if (id === "phone_link") {
      return {
        name: `Device link${plain(field) ? `: ${plain(field).toLowerCase()}` : ""}`,
        where: inSettings("pairing"),
        from: onOffIfBool(field, change.from),
        to: onOffIfBool(field, change.to),
      };
    }
  }
  const tab = TABLE_TABS[table.replace(/ /g, "_")];
  const subject = table === "settings" ? plain(id) : `${plain(table)}: ${id}`;
  const part = field === "entry" ? "" : plain(field).toLowerCase();
  return {
    name: part ? `${subject} · ${part}` : subject,
    where: tab ? inSettings(tab) : null,
    from: change.from,
    to: change.to,
  };
}

function onOffIfBool(field: string, value: string | null): string | null {
  return value !== null && field.endsWith("enabled") ? onOff(value) : value;
}
