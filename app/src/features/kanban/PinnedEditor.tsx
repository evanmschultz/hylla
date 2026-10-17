/**
 * A linked file's pinned bytes in the app's own code editor, read-only:
 * the same highlighting, theme and font as every file the app opens, with
 * the linked range marked and scrolled to the top. It holds bytes the
 * desktop read by the link's pin, never a file on disk, so nothing here can
 * save, and nothing here reads today's version.
 */

import { buildSharedExtensions } from "@/modules/editor/lib/extensions";
import {
  type LanguageResult,
  resolveLanguage,
} from "@/modules/editor/lib/languageResolver";
import { EDITOR_THEME_EXT } from "@/modules/editor/lib/themes";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  DEFAULT_THEME_ID,
  resolveEditorThemeId,
  useThemeIfAny,
} from "@/modules/theme";
import { readFastThemeId } from "@/modules/theme/fastPath";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import CodeMirror from "@uiw/react-codemirror";
import { type ReactElement, useEffect, useMemo, useState } from "react";
import type { LinkedLines } from "./LinkedFile";
import { hangingWrap, linkedRange } from "./pinnedWrap";

/**
 * The editor theme every file opens in. The standalone board route mounts
 * no theme provider; there the theme the page painted from storage stands.
 */
function usePinnedTheme(): Extension {
  const pref = usePreferencesStore((s) => s.editorTheme);
  const theme = useThemeIfAny();
  return useMemo(() => {
    const mode =
      theme?.resolvedMode ??
      (document.documentElement.classList.contains("dark") ? "dark" : "light");
    const id = resolveEditorThemeId(
      pref,
      theme?.themeId ?? readFastThemeId(DEFAULT_THEME_ID),
      theme?.customThemes ?? [],
      mode,
    );
    return EDITOR_THEME_EXT[id] ?? EDITOR_THEME_EXT.atomone;
  }, [pref, theme]);
}

export function PinnedEditor({
  text,
  fileName,
  lines,
  wrap,
  label,
  focusOnOpen,
}: {
  text: string;
  fileName: string;
  lines: LinkedLines;
  wrap: boolean;
  /** What a screen reader hears for the code. */
  label: string;
  /** Focus the code once it is drawn: not on a phone, where it brings up no keyboard but steals the tap. */
  focusOnOpen: boolean;
}): ReactElement {
  const theme = usePinnedTheme();
  const [language, setLanguage] = useState<LanguageResult | null>(null);
  useEffect(() => {
    let live = true;
    resolveLanguage(fileName).then(
      (l) => live && setLanguage(l),
      // A file with no known language still shows, as plain text.
      () => live && setLanguage(null),
    );
    return () => {
      live = false;
    };
  }, [fileName]);
  const extensions = useMemo<Extension[]>(
    () => [
      ...buildSharedExtensions(),
      EditorState.readOnly.of(true),
      // Line numbers are how a linked range is read: full strength here,
      // not the faded numbers of an editor someone is typing in.
      EditorView.theme({
        ".cm-gutters, .cm-lineNumbers .cm-gutterElement": {
          color: "var(--muted-foreground) !important",
          opacity: "1 !important",
        },
      }),
      // Reached by Tab where it takes no typing (the phone), so the keyboard
      // and a screen reader can still scroll it.
      EditorView.contentAttributes.of({ "aria-label": label, tabindex: "0" }),
      language?.ext ?? [],
      lines === undefined ? [] : linkedRange(lines.start, lines.end),
      wrap ? hangingWrap() : [],
    ],
    [label, language, lines, wrap],
  );
  return (
    <div
      data-pinned-editor=""
      // The ring sits on the box: the shared editor theme turns CodeMirror's
      // own focus outline off, so without it focus in the code is unseen.
      className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-md border bg-card focus-within:outline-2 focus-within:-outline-offset-2 focus-within:outline-ring"
    >
      <CodeMirror
        value={text}
        theme={theme}
        extensions={extensions}
        editable={focusOnOpen}
        readOnly
        height="100%"
        className="min-h-0 flex-1 overflow-hidden"
        basicSetup={{
          lineNumbers: true,
          foldGutter: false,
          highlightActiveLine: false,
          highlightActiveLineGutter: false,
          autocompletion: false,
          closeBrackets: false,
          bracketMatching: false,
          highlightSelectionMatches: false,
          searchKeymap: true,
        }}
        onCreateEditor={(view) => {
          if (lines !== undefined && lines.start <= view.state.doc.lines) {
            view.dispatch({
              effects: EditorView.scrollIntoView(
                view.state.doc.line(lines.start).from,
                { y: "start", yMargin: 24 },
              ),
            });
          }
          if (focusOnOpen) view.focus();
        }}
      />
    </div>
  );
}
