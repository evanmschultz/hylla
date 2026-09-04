/**
 * The claimant `settled-summary.spec.ts` cannot be.
 *
 * The bound-check filter in `unaccountedReadiness` — discount a hit only where
 * some literal the behavioural selection ADMITS wholly contains it — is
 * observable only through a claimant carrying a literal that selection REJECTS.
 * With the filter such a literal's own readiness bytes surface and must be
 * declared; without it they are discounted away and the declaration goes stale.
 * No shipped spec carries one, so deleting the filter changes nothing anyone
 * measures. The spec that defines the filter cannot supply the case either: it
 * is declared `fixture`, which exempts it from BOTH the scan and the tripwire.
 * Hence a separate file, and hence this one.
 *
 * Nothing imports these. The file is read as BYTES by the ledger scan, which is
 * the whole of its job.
 */

/** The shipped bounded shape, held to the bound like any claimant's matcher. */
export const SETTLED =
  /nodes:\s*([1-9]\d*)\s*·\s*edges:\s*\d+\s*·\s*rendered:\s*\1\s*·\s*renderer:\s*ready(?![\w-])/;

/**
 * Readiness read off the trailing term alone. The anchor makes it refuse a whole
 * summary, so the behavioural selection rejects it and the bound check never sees
 * it — which is exactly why it buys no discount and its bytes land in `LEDGER` as
 * declared residue. That declaration is what an absent filter would silently
 * invalidate.
 */
export const TRAILING_TERM = /^renderer:\s*ready(?![\w-])/;
