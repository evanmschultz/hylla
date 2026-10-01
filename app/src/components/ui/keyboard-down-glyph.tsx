/**
 * iOS's own dismiss glyph (SF Symbol `keyboard.chevron.compact.down`), drawn
 * here because the icon set has no keyboard-down, and a reader looks for the
 * shape the system taught them rather than for a word.
 */
export function KeyboardDownGlyph() {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width={22}
      height={22}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <rect x="2.5" y="3" width="19" height="12.5" rx="2.2" />
      <path d="M6 7h.01M9.3 7h.01M12.6 7h.01M15.9 7h.01M18 7h.01M6.6 10h.01M9.9 10h.01M13.2 10h.01M16.5 10h.01M8 12.6h8" />
      <path d="M9 18.5l3 2.3 3-2.3" />
    </svg>
  );
}
