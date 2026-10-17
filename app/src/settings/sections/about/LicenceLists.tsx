import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Fold } from "@/components/ui/fold-bar";
import { Input } from "@/components/ui/input";
import { useEffect, useId, useMemo, useState } from "react";
import {
  type LicenceView,
  type LoadTexts,
  useLicenceDialog,
} from "./LicenceTextDialog";
import type { TextRef } from "./licenceTexts";

/** One package in `settings/licences.json` (written by `cargo xtask licences`). */
export type Licensed = {
  name: string;
  version: string;
  license: string;
  url?: string;
  /**
   * Its own licence texts, then its attribution files, then the standard text
   * of each licence it names but ships no text of, then any notices it ships.
   */
  texts: TextRef[];
  /** With a standard text: the authors its manifest declares, possibly none. */
  authors?: string[];
};

/**
 * A standard text does not name this package's holder (LGPL's names the FSF,
 * whose copyright is in the licence itself). So the line points to who the
 * package itself names: its manifest's authors, and its attribution files.
 * It never says nobody is named while an attribution file is shown.
 */
function standardHolder(
  authors: string[] | undefined,
  attribution: string[],
): string {
  const parts = [
    "This standard text does not name this package's copyright holder.",
  ];
  const named = authors ?? [];
  if (named.length > 0) parts.push(`Its manifest names: ${named.join(", ")}.`);
  if (attribution.length > 0) {
    const files = attribution.length === 1 ? "file" : "files";
    const also = named.length > 0 ? "See also" : "See";
    parts.push(`${also} its ${listed(attribution)} ${files}.`);
  } else if (named.length === 0) {
    parts.push("Its manifest names no authors.");
  }
  return parts.join(" ");
}

/** "A", "A and B", "A, B and C". */
function listed(items: string[]): string {
  return items.length < 2
    ? items.join("")
    : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

export function packageView(p: Licensed): LicenceView {
  const standard = p.texts.filter((t) => t.standard).map((t) => t.file);
  const attribution = p.texts.filter((t) => t.attribution).map((t) => t.file);
  const shown =
    standard.length === 1 ? "the standard text is" : "the standard texts are";
  // Says what is shown, never that no file holds a licence: a vendored or
  // quoted copy of the same words (libsql-ffi's bundled LICENSE, cesu8's
  // COPYRIGHT-RUST.txt) would make that false.
  return {
    title: `${p.name} ${p.version}`,
    description:
      standard.length > 0
        ? `${p.license}. For ${listed(standard)}, ${shown} shown.`
        : p.license,
    standardHolder:
      standard.length > 0 ? standardHolder(p.authors, attribution) : undefined,
    pick: () => p.texts,
  };
}

export type LicenceFile = { rust: Licensed[]; npm: Licensed[] };

/** Loaded on first view: the lists are large and only this page reads them. */
export function loadLicences(): Promise<LicenceFile> {
  return import("../../licences.json").then((m) => m.default as LicenceFile);
}

export function matches(p: Licensed, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return (
    p.name.toLowerCase().includes(q) || p.license.toLowerCase().includes(q)
  );
}

function Group({
  title,
  items,
  query,
  testId,
  openText,
}: {
  title: string;
  items: Licensed[];
  query: string;
  testId: string;
  openText: (view: LicenceView, from: HTMLElement) => void;
}) {
  const shown = useMemo(
    () => items.filter((p) => matches(p, query)),
    [items, query],
  );
  const count =
    shown.length === items.length
      ? `${items.length}`
      : `${shown.length} of ${items.length}`;
  // A search opens every list, so what it finds is in view; clearing it
  // folds them again.
  const searching = query.trim() !== "";
  const [folded, setFolded] = useState(!searching);
  // Adjusted while rendering, never in an effect: an effect run after the
  // first draw would fold a list a press had opened in the meantime.
  const [wasSearching, setWasSearching] = useState(searching);
  if (searching !== wasSearching) {
    setWasSearching(searching);
    setFolded(!searching);
  }
  return (
    <Fold
      title={title}
      label={
        <>
          {title} <span className="text-muted-foreground">({count})</span>
        </>
      }
      what={`${title} (${count})`}
      folded={folded}
      onFoldedChange={setFolded}
      className="rounded-xl border border-border/60 bg-card/60"
      barClassName="rounded-xl px-3"
      labelClassName="text-label"
      testId={testId}
    >
      {shown.length === 0 ? (
        <p className="px-3 pb-3 text-body text-muted-foreground">No match.</p>
      ) : (
        <ul className="max-h-80 overflow-y-auto border-t border-border/60 px-3 py-2 text-body">
          {shown.map((p) => (
            <li
              key={`${p.name}@${p.version}`}
              className="flex flex-wrap items-baseline justify-between gap-x-3 py-0.5"
            >
              {/* The name never gives way: a row that loses it says nothing.
                  Where both do not fit, the licence moves to its own line and
                  wraps there, rather than being squeezed to nothing. */}
              <span className="max-w-full shrink-0 break-words">
                {p.name}{" "}
                <span className="font-mono text-small text-muted-foreground">
                  {p.version}
                </span>
              </span>
              <button
                type="button"
                onClick={(e) => openText(packageView(p), e.currentTarget)}
                aria-label={`${p.license}: licence text of ${p.name} ${p.version}`}
                className="ml-auto min-w-0 rounded-sm text-right break-words text-muted-foreground underline decoration-muted-foreground/40 underline-offset-2 outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/30"
              >
                {p.license}
              </button>
            </li>
          ))}
        </ul>
      )}
    </Fold>
  );
}

export function LicenceLists({
  load = loadLicences,
  loadTexts,
}: {
  load?: () => Promise<LicenceFile>;
  loadTexts?: LoadTexts;
}) {
  const [file, setFile] = useState<LicenceFile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const filterId = useId();
  const { open, dialog } = useLicenceDialog(loadTexts);

  useEffect(() => {
    let live = true;
    load()
      .then((f) => live && setFile(f))
      .catch((e: unknown) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [load]);

  return (
    <section
      aria-labelledby="about-licences-heading"
      className="flex flex-col gap-3 break-words"
      data-testid="about-licences"
    >
      <h2 id="about-licences-heading" className="text-section">
        Open-source licences
      </h2>
      <p className="text-body text-muted-foreground">
        Hylla is built with these packages. Each keeps its own licence. Choose a
        licence to read its full text.
      </p>

      {error ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Could not load the licence lists</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}

      {file === null && !error ? (
        <p className="text-body text-muted-foreground" role="status">
          Loading…
        </p>
      ) : null}

      {file ? (
        <>
          <div className="flex flex-col gap-1.5">
            <label htmlFor={filterId} className="text-label">
              Find a package or licence
            </label>
            <Input
              id={filterId}
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="e.g. serde or MIT"
              className="h-8"
              autoComplete="off"
              spellCheck={false}
            />
          </div>
          <Group
            title="Rust crates"
            items={file.rust}
            query={query}
            testId="about-licences-rust"
            openText={open}
          />
          <Group
            title="npm packages"
            items={file.npm}
            query={query}
            testId="about-licences-npm"
            openText={open}
          />
        </>
      ) : null}
      {dialog}
    </section>
  );
}
