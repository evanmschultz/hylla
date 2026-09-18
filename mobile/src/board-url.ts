// Board URL validation. Pure: no store, no DOM, so vitest runs it without a
// webview. The user declares the URL; there is no compiled default (INV-001).

/** Outcome of {@link parseBoardUrl}: a normalised URL, or a message to show. */
export type BoardUrlResult =
  | { readonly ok: true; readonly url: string }
  | { readonly ok: false; readonly message: string };

/**
 * Accepts an http or https URL that names a host; normalises the pathname
 * to end in `/` so the stored value is stable and the hosted board's
 * relative `/api/events` resolves against its origin. Everything else is
 * rejected with a user-facing message — never coerced.
 */
export function parseBoardUrl(input: string): BoardUrlResult {
  const trimmed = input.trim();
  if (trimmed === "") {
    return { ok: false, message: "Enter the board URL." };
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return { ok: false, message: `Not a URL: ${trimmed}` };
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return { ok: false, message: `Only http and https are supported, got ${parsed.protocol}` };
  }
  if (parsed.hostname === "") {
    return { ok: false, message: `No host in ${trimmed}` };
  }
  if (!parsed.pathname.endsWith("/")) {
    parsed.pathname = `${parsed.pathname}/`;
  }
  return { ok: true, url: parsed.href };
}
