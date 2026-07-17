// xfile ts fixture: re-exports `make` again through `index` (hop 2) — the
// resolver must chase barrel -> index -> models.
export { make } from "./index";
