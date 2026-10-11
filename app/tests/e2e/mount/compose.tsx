/**
 * The phone terminal's own bar and its Compose box, under a screen of text,
 * for a spec to drive in a real browser. The phone build's page needs a paired
 * desktop to hold a terminal at all, so this mounts the same bar for a leaf
 * with no shell behind it: everything the bar and the box do is the app's own,
 * and nothing answers in place of the desktop.
 *
 * Served by Vite as source, as `terminalKeys.tsx` is.
 */
import "@/mobile/phoneInputs.css";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { TerminalKeyBar } from "@/modules/terminal/components/TerminalKeyBar";
import { createRoot } from "react-dom/client";

/** A leaf no shell was ever started for. */
const LEAF = 1;

/** Every row full to the right edge, as a terminal's output is. */
const ROWS = Array.from({ length: 40 }, (_, i) =>
  `${i} `.padEnd(120, "terminal output "),
);

export function mountCompose(
  options: {
    autocorrect?: boolean;
    /** The terminal's folder on the desktop, for a file added in Compose. */
    cwd?: string;
  } = {},
): void {
  if (options.autocorrect !== undefined) {
    // As the stored setting arrives on a phone that turned it off.
    usePreferencesStore.setState({
      terminalComposeAutocorrect: options.autocorrect,
    });
  }
  const host = document.createElement("div");
  host.setAttribute("data-testid", "compose-host");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    flexDirection: "column",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(
    <>
      <div className="relative min-h-0 flex-1 overflow-hidden">
        <pre className="absolute inset-0 m-0 overflow-hidden font-mono text-sm">
          {ROWS.join("\n")}
        </pre>
      </div>
      <TerminalKeyBar leafId={LEAF} cwd={options.cwd ?? null} />
    </>,
  );
}
