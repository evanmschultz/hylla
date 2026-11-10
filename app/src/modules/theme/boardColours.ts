import type { ThemeVariant } from "./types";

const ANSI_BOARD_COLOURS: Readonly<Record<string, number>> = {
  red: 1,
  orange: 11,
  yellow: 3,
  green: 2,
  teal: 6,
  blue: 4,
  purple: 5,
  pink: 13,
  grey: 8,
};

/** Escaping keeps user-declared names in one CSS custom-property name. */
export function boardColourToken(name: string): string {
  const safe = Array.from(name, (c) =>
    /^[a-z0-9-]$/.test(c) ? c : `_${c.codePointAt(0)?.toString(16)}_`,
  ).join("");
  return `--board-colour-${safe}`;
}

export function boardColours(variant: ThemeVariant): Record<string, string> {
  const ansi = variant.terminal?.ansi;
  const derived = Object.fromEntries(
    Object.entries(ANSI_BOARD_COLOURS).flatMap(([name, index]) =>
      ansi?.[index] ? [[name, ansi[index]]] : [],
    ),
  );
  return { ...derived, ...variant.boardColours };
}
