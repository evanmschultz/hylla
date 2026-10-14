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
