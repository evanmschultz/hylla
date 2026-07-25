export type ContextChip =
  | {
      key: string;
      kind: "selection";
      source: "terminal" | "editor";
      lines: number;
    }
  | { key: string; kind: "file"; name: string; lines: number }
  | { key: string; kind: "snippet"; name: string };

const SELECTION_RE =
  /<selection\s+source="(terminal|editor)">\n?([\s\S]*?)\n?<\/selection>/g;
const FILE_RE = /<file\s+name="([^"]+)"[^>]*>\n?([\s\S]*?)\n?<\/file>/g;
const SNIPPET_RE = /<snippet\s+name="([^"]+)">\n?[\s\S]*?\n?<\/snippet>/g;

function countLines(text: string): number {
  if (!text) return 0;
  const trimmed = text.replace(/\n+$/, "");
  if (!trimmed) return 0;
  return trimmed.split("\n").length;
}

function contextChipKey(
  kind: ContextChip["kind"],
  identity: string,
  occurrence: number,
): string {
  return JSON.stringify([kind, identity, occurrence]);
}

export function stripUserContextBlocks(text: string): {
  text: string;
  chips: ContextChip[];
} {
  const chips: ContextChip[] = [];
  const occurrences = new Map<string, number>();

  function nextKey(kind: ContextChip["kind"], identity: string): string {
    const semanticIdentity = JSON.stringify([kind, identity]);
    const occurrence = occurrences.get(semanticIdentity) ?? 0;
    occurrences.set(semanticIdentity, occurrence + 1);
    return contextChipKey(kind, identity, occurrence);
  }

  let out = text;
  out = out.replace(
    SELECTION_RE,
    (_match, sourceValue: string, body: string) => {
      const source = sourceValue === "editor" ? "editor" : "terminal";
      chips.push({
        key: nextKey("selection", source),
        kind: "selection",
        source,
        lines: countLines(body),
      });
      return "";
    },
  );
  out = out.replace(FILE_RE, (_match, name: string, body: string) => {
    chips.push({
      key: nextKey("file", name),
      kind: "file",
      name,
      lines: countLines(body),
    });
    return "";
  });
  out = out.replace(SNIPPET_RE, (_match, name: string) => {
    chips.push({
      key: nextKey("snippet", name),
      kind: "snippet",
      name,
    });
    return "";
  });

  return {
    text: out.trim(),
    chips,
  };
}
