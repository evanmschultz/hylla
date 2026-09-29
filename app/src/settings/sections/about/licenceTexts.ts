// `?url`, not a JSON import: the texts are over a megabyte, so they ship as
// a plain asset fetched when someone opens one, never as bundled script.
import textsUrl from "../../licence-texts.json?url";

/**
 * One file of a package's licence texts, by the id of its stored body.
 * `standard`: the standard text of a licence the package names but ships no
 * text of, and `file` is that licence's SPDX id. `attribution`: a file at the
 * package's root naming who wrote it or holds its copyright (`AUTHORS`,
 * `CONTRIBUTORS`, `COPYRIGHT`).
 */
export type TextRef = {
  file: string;
  id: string;
  standard?: boolean;
  attribution?: boolean;
};

/** `settings/licence-texts.json`, written by `cargo xtask licences`. */
export type LicenceTexts = {
  /** SPDX id to the standard text of that licence. */
  standard: Record<string, string>;
  /**
   * Text id to the blanks that standard text keeps as published, such as
   * NCSA's licensor name. The page names each beside its text, so it never
   * reads as a gap we left.
   */
  placeholders: Record<string, string[]>;
  /** Hylla's own LICENSE and NOTICE. */
  hylla: TextRef[];
  /** The Terax licence kept with the fork. */
  terax: TextRef[];
  texts: Record<string, string>;
};

let cached: Promise<LicenceTexts> | null = null;

/** Fetched once per window; a failed fetch is not cached, so a retry can succeed. */
export function loadLicenceTexts(): Promise<LicenceTexts> {
  if (!cached) {
    const pending = fetch(textsUrl).then(async (r) => {
      if (!r.ok)
        throw new Error(`The licence texts did not load (${r.status}).`);
      return (await r.json()) as LicenceTexts;
    });
    pending.catch(() => {
      cached = null;
    });
    cached = pending;
  }
  return cached;
}
