/**
 * The devserver address every spec must agree on.
 *
 * WHY A MODULE RATHER THAN A CONSTANT PER SPEC: `HYLLA_E2E_PORT_OFFSET` moves
 * the devserver so a worktree lane can run this tier against its own branch
 * (`README.md`). A spec that spells the pinned `127.0.0.1:4952` into a
 * `page.route` pattern does not move with it, and the failure is SILENT in the
 * dangerous direction — the pattern simply never matches, so the shim that was
 * meant to intercept or abort a request quietly lets the real one through and
 * the test asserts against the wrong thing.
 *
 * `playwright.config.ts` exports `HYLLA_FE_API_ADDR`, so the fallback here is
 * only for a spec run outside that config.
 */
export const BACKEND_ADDR = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

export const BACKEND_URL = `http://${BACKEND_ADDR}`;

/** Regex-escapes the dots and any port digits in the resolved address. */
function escapeForRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Matches devserver requests for `page.route`, whatever port the lane offset
 * put them on. `path` appends a pattern AFTER the address — pass it already
 * regex-escaped, exactly as the inline literal it replaces was.
 */
export function backendRoute(path = ""): RegExp {
  return new RegExp(`${escapeForRegExp(BACKEND_ADDR)}${path}`);
}
