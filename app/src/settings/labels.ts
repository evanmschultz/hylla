/**
 * The Settings window's names for the settings an agent may ask to change.
 * They are written once, in `hylla-settings` (`labels.rs`), which also names
 * them on every settings request, its pushed question and its answer; this
 * file reads that table as the crate writes it, so no name has a second copy.
 */

import table from "./settingLabels.json";

type FieldId = keyof typeof table.fields;

/** Each row's name, by the app's handle for it. */
export const SETTING_LABELS: { readonly [K in FieldId]: string } =
  Object.fromEntries(
    Object.entries(table.fields).map(([id, f]) => [id, f.name]),
  ) as { readonly [K in FieldId]: string };

/** The Settings tabs a named setting lives on, by tab id. */
export const SETTING_TABS: Readonly<Record<string, string>> = table.tabs;

const MODEL_SLOTS: Readonly<Record<string, string>> = table.models;

/**
 * Each field of a model slot's row, by its name in the row, as the Models tab
 * labels it and every settings request names it.
 */
export const MODEL_FIELD_LABELS: {
  readonly [K in keyof typeof table.model_fields]: string;
} = table.model_fields;

/**
 * A model slot's name, as `labels.rs` gives it: its own name, or its id in
 * words ("summaries" reads "Summaries model"). Never the id itself. A test
 * holds this to the crate's own answers in `model_name_examples`.
 */
export function modelSlotName(algoId: string): string {
  const named = MODEL_SLOTS[algoId];
  if (named !== undefined) return named;
  const words = algoId
    .split(/[._\s]+/)
    .filter((w) => w !== "")
    .join(" ");
  if (words === "") return "Model";
  return `${words.charAt(0).toUpperCase()}${words.slice(1)} model`;
}
