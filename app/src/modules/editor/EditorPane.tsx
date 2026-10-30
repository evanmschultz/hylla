import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { More } from "@/components/ui/fold-more";
import { stepHit } from "@/lib/findInDom";
import { NOT_THERE } from "@/lib/osRefusal";
import { useViewZoom } from "@/lib/useViewZoom";
import { useKeyboardKeys } from "@/mobile/KeyboardKeysBar";
import { endpointIdFromCompatModel } from "@/modules/ai/config";
import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { lspFormatDocument, useLspExtension } from "@/modules/lsp";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { acceptCompletion, startCompletion } from "@codemirror/autocomplete";
import { redo, redoDepth, undo, undoDepth } from "@codemirror/commands";
import {
  findNext,
  findPrevious,
  gotoLine,
  openSearchPanel,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { EditorView, keymap, type ViewUpdate } from "@codemirror/view";
import FloppyDiskIcon from "@hugeicons/core-free-icons/FloppyDiskIcon";
import RedoIcon from "@hugeicons/core-free-icons/RedoIcon";
import UndoIcon from "@hugeicons/core-free-icons/UndoIcon";
import { vim } from "@replit/codemirror-vim";
import CodeMirror, { type ReactCodeMirrorRef } from "@uiw/react-codemirror";
import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import { DraftOffer } from "./DraftOffer";
import {
  inlineCompletion,
  triggerInlineCompletion,
} from "./lib/autocomplete/inlineExtension";
import { useFocusAutoSave } from "./lib/autoSave";
import {
  clampTextZoom,
  FIND_ROOM_VAR,
  type FileFinder,
  findRoomOf,
  useCardFileFull,
  useOfferEdit,
  useOfferFinder,
} from "./lib/cardFileView";
import { diagnosticsReporter } from "./lib/diagnosticsReporter";
import { useDiagnosticsStore } from "./lib/diagnosticsStore";
import { useEditorDraft } from "./lib/drafts";
import {
  buildSharedExtensions,
  DEFAULT_INDENT,
  EDITOR_ZOOM_VAR,
  indentCompartment,
  indentExtension,
  languageCompartment,
  lspCompartment,
  vimCompartment,
  wrapCompartment,
} from "./lib/extensions";
import {
  applyFormattedContent,
  readFileText,
  resolveFormatter,
  runExternalFormatter,
} from "./lib/externalFormat";
import { findMarks, setFindMarks } from "./lib/findMarks";
import { detectIndentUnit } from "./lib/indent";
import { type LanguageResult, resolveLanguage } from "./lib/languageResolver";
import { useLinkedFile } from "./lib/linkedFiles";
import { useAutocompleteKey } from "./lib/useAutocompleteKey";
import { FORCE_READ_LIMIT, useDocument } from "./lib/useDocument";
import { useEditorThemeExt } from "./lib/useEditorThemeExt";
import { initVimGlobals, vimHandlersExtension } from "./lib/vim";
import { MediaView, mediaKindOf } from "./MediaView";

initVimGlobals();

export type EditorPaneHandle = {
  setQuery: (q: string) => void;
  findNext: () => void;
  findPrevious: () => void;
  clearQuery: () => void;
  /** Open CodeMirror's find/replace panel. */
  openSearch: () => void;
  focus: () => void;
  getSelection: () => string | null;
  getPath: () => string;
  /** Re-read the file from disk. Skips silently if the buffer is dirty. */
  reload: () => boolean;
  /** Move the cursor to a 1-based line and center it, once content is ready. */
  gotoLine: (line: number) => void;
  /** Apply CodeMirror's undo/redo commands. */
  undo: () => void;
  redo: () => void;
  /** Request an AI ghost suggestion at the cursor. */
  triggerAiComplete: () => void;
  /** Open CodeMirror's completion popup. */
  triggerCodeComplete: () => void;
  /** The one save path: format-on-save, then the conflict-checked write. */
  save: () => Promise<boolean>;
};

type Props = {
  path: string;
  /** The visible tab. Leaving it counts as focus leaving the editor. */
  active?: boolean;
  overrideLanguage?: string | null;
  onDirtyChange?: (dirty: boolean) => void;
  onSaved?: () => void;
  onClose?: () => void;
};

// Above this, syntax highlighting and LSP are disabled: a multi-MB lezer
// parse tree and a didOpen of that size cost far more than they give.
const SYNTAX_MAX_BYTES = 4 * 1024 * 1024;

/** Whether the text takes typing; a card's file on the phone opens without. */
const editCompartment = new Compartment();

/**
 * Typing on or off. Off, the text is no field at all (no caret, no
 * keyboard), so a tap is the viewer's; its words can still be selected.
 */
function editable(on: boolean) {
  return on
    ? [EditorView.editable.of(true), EditorState.readOnly.of(false)]
    : [EditorView.editable.of(false), EditorState.readOnly.of(true), NO_CARET];
}

// A caret drawn where nothing can be typed reads as a field that ignores the
// keyboard; a tap that focused the words would otherwise leave one blinking.
const NO_CARET = EditorView.theme({ ".cm-cursorLayer": { display: "none" } });

/**
 * Room for Find's bar over a card's file (`FIND_ROOM_VAR`): the code can
 * scroll its last line above the bar, and a hit brought into view is kept
 * above it. Outside a card's file the room is 0 and nothing changes.
 */
const FIND_ROOM = [
  EditorView.theme({
    ".cm-content": {
      // The editor's own 4 px under the last line, plus the bar's room.
      paddingBottom: `calc(0.25rem + var(${FIND_ROOM_VAR}, 0rem))`,
    },
  }),
  EditorView.scrollMargins.of((view) => ({ bottom: findRoomOf(view.dom) })),
];

/**
 * Where the first line whose top is in view starts: the place to put a
 * caret that must not scroll the code. A line cut off at the top is passed
 * over, so the caret is never above the view.
 */
export function firstLineInView(view: EditorView, covered = 0): number {
  const top = Math.max(
    0,
    view.scrollDOM.getBoundingClientRect().top + covered - view.documentTop,
  );
  const block = view.lineBlockAtHeight(top);
  if (block.top >= top - 1 || block.to >= view.state.doc.length) {
    return block.from;
  }
  return view.lineBlockAtHeight(block.bottom + 1).from;
}

/**
 * How much of the top of the code the controls of a card's file cover while
 * they show, in px; 0 when they are hidden or the code is not in one.
 */
function coveredByControls(view: EditorView): number {
  const file = view.dom.closest('[data-controls="shown"]');
  const bar = file?.querySelector('[data-testid="card-file-controls"]');
  if (bar == null) return 0;
  return Math.max(
    0,
    bar.getBoundingClientRect().bottom -
      view.scrollDOM.getBoundingClientRect().top,
  );
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/**
 * Find in the code (DL-677 item 5), with CodeMirror's own search query: every
 * hit is marked (`findMarks.ts`) and the current one brought to the middle.
 * The selection and focus are left alone, so a phone's keyboard stays down.
 */
function codeFinder(view: () => EditorView | undefined): FileFinder {
  let query = new SearchQuery({ search: "" });
  let at = 0;
  const hits = (v: EditorView): { from: number; to: number }[] => {
    if (query.search === "") return [];
    const found: { from: number; to: number }[] = [];
    const cursor = query.getCursor(v.state);
    for (let r = cursor.next(); !r.done; r = cursor.next()) found.push(r.value);
    return found;
  };
  const show = (v: EditorView, list: { from: number; to: number }[]) => {
    const hit = at === 0 ? undefined : list[at - 1];
    v.dispatch({
      effects: [
        setFindMarks.of({ hits: list, current: at - 1 }),
        ...(hit === undefined
          ? []
          : [EditorView.scrollIntoView(hit.from, { y: "center" })]),
      ],
    });
    return { count: list.length, at };
  };
  const step = async (by: 1 | -1) => {
    const v = view();
    if (v === undefined) return { count: 0, at: 0 };
    // The text may have changed since the last step: counted afresh.
    const list = hits(v);
    at = stepHit(Math.min(at, list.length), list.length, by);
    return show(v, list);
  };
  return {
    async find(search) {
      const v = view();
      query = new SearchQuery({ search, caseSensitive: false, literal: true });
      if (v === undefined) return { count: 0, at: 0 };
      v.dispatch({ effects: setSearchQuery.of(query) });
      const list = hits(v);
      at = list.length === 0 ? 0 : 1;
      return show(v, list);
    },
    next: () => step(1),
    previous: () => step(-1),
    clear() {
      query = new SearchQuery({ search: "" });
      at = 0;
      view()?.dispatch({
        effects: [
          setSearchQuery.of(query),
          setFindMarks.of({ hits: [], current: -1 }),
        ],
      });
    },
  };
}

/**
 * Why a file did not open. A file that is not there is said in plain words,
 * the system's own words kept behind More; any other refusal is said as the
 * system said it, since there are no plainer words for it here.
 */
function ReadRefusal({ message }: { message: string }) {
  if (!NOT_THERE.test(message.trim())) return <>{message}</>;
  return (
    <>
      <div>This file is gone or was moved.</div>
      <More title="More">{message}</More>
    </>
  );
}

// memo: EditorStack passes identity-stable props, so background editors
// skip re-rendering entirely when App re-renders (terminal events, tab churn).
export const EditorPane = memo(
  forwardRef<EditorPaneHandle, Props>(function EditorPane(props, ref) {
    const {
      path,
      active = true,
      overrideLanguage,
      onDirtyChange,
      onSaved,
      onClose,
    } = props;

    const {
      doc,
      dirty,
      needsSave,
      onChange,
      save,
      reload,
      adoptDiskText,
      openAnyway,
      createFile,
    } = useDocument({
      path,
      onDirtyChange,
    });
    const draft = useEditorDraft({
      enabled: isPhoneBuild(),
      path,
      ready: doc.status === "ready",
      failed: doc.status === "error",
      diskContent: doc.status === "ready" ? doc.content : null,
      dirty,
      apply: (content) => {
        const view = cmRef.current?.view;
        view?.dispatch({
          changes: { from: 0, to: view.state.doc.length, insert: content },
        });
      },
    });
    const noteDraft = draft.note;
    const [creating, setCreating] = useState(false);
    const discardDraft = draft.discard;
    const saveDraftAsNew = useCallback(async () => {
      const kept = draft.offer;
      if (!kept) return;
      setCreating(true);
      try {
        const result = await createFile(kept.content);
        if (result === "saved") discardDraft();
        else if (result === "exists") {
          // The file is read again, and the edits are offered against it.
          toast.error(
            `Not saved: ${path.split(/[\\/]/).pop() ?? path} is there`,
            {
              description: "It was left as it is. Your edits are still kept.",
            },
          );
        }
      } finally {
        setCreating(false);
      }
    }, [draft.offer, createFile, discardDraft, path]);
    const handleChange = useCallback(
      (next: string) => {
        onChange(next);
        noteDraft(next);
      },
      [onChange, noteDraft],
    );
    const reloadRef = useRef(reload);
    reloadRef.current = reload;
    const adoptDiskTextRef = useRef(adoptDiskText);
    adoptDiskTextRef.current = adoptDiskText;
    const cmRef = useRef<ReactCodeMirrorRef>(null);
    const themeExt = useEditorThemeExt();
    const vimMode = usePreferencesStore((s) => s.vimMode);
    const editorWordWrap = usePreferencesStore((s) => s.editorWordWrap);
    const languageRef = useRef<string | null>(null);
    const [langId, setLangId] = useState<string | null>(null);
    // What the history holds, so Undo and Redo say before they are pressed
    // whether they would do anything.
    const [history, setHistory] = useState({ undo: false, redo: false });
    const handleUpdate = useCallback((update: ViewUpdate) => {
      const next = {
        undo: undoDepth(update.state) > 0,
        redo: redoDepth(update.state) > 0,
      };
      setHistory((was) =>
        was.undo === next.undo && was.redo === next.redo ? was : next,
      );
    }, []);
    const apiKeyRef = useAutocompleteKey();
    // Stabilize save + onSaved via refs so the extensions array never changes
    // identity — a new identity makes @uiw/react-codemirror reconfigure the
    // whole state, wiping the language compartment.
    const saveRef = useRef(save);
    saveRef.current = save;
    const onSavedRef = useRef(onSaved);
    onSavedRef.current = onSaved;
    const onCloseRef = useRef(onClose);
    onCloseRef.current = onClose;
    const lspActiveRef = useRef(false);
    const warnedNoLspRef = useRef(false);
    const warnedNoFormatRef = useRef(false);

    const performSave = useCallback(async (): Promise<boolean> => {
      const view = cmRef.current?.view;
      const prefs = usePreferencesStore.getState();
      const formatter = resolveFormatter(languageRef.current, prefs);
      if (prefs.editorFormatOnSave && formatter === "lsp" && view) {
        if (lspActiveRef.current) {
          let res: "done" | "unsupported" = "done";
          try {
            res = await lspFormatDocument(view);
          } catch (e) {
            toast.error("Language server format failed", {
              description: String(e),
            });
          }
          if (res === "unsupported" && !warnedNoFormatRef.current) {
            warnedNoFormatRef.current = true;
            toast.warning("Format on save skipped", {
              description:
                "The active language server has no formatter. Pick an external one in Settings (Ruff for Python, Prettier, rustfmt, ...).",
            });
          }
        } else if (!warnedNoLspRef.current) {
          warnedNoLspRef.current = true;
          toast.warning("Format on save skipped", {
            description:
              "No active language server for this file. Enable one in the statusbar, or pick an external formatter in Settings.",
          });
        }
      }
      // Snapshot before save: edits typed during the formatter round-trip
      // must not be clobbered by the disk read-back.
      const docAtSave = view?.state.doc;
      const saved = await saveRef.current();
      if (!saved) return false;
      if (prefs.editorFormatOnSave && formatter !== "lsp") {
        const error = await runExternalFormatter(
          formatter,
          pathRef.current,
          prefs.editorCustomFormatCommand,
        );
        if (error) {
          toast.error(`${formatter} format failed`, { description: error });
        } else {
          const readBack = await readFileText(pathRef.current);
          if (readBack !== null && view && view.state.doc === docAtSave) {
            applyFormattedContent(
              view,
              adoptDiskTextRef.current(readBack.text, readBack.mtime),
            );
          }
        }
      }
      onSavedRef.current?.();
      return true;
    }, []);
    const performSaveRef = useRef(performSave);
    performSaveRef.current = performSave;
    const focusAutoSave = useFocusAutoSave(
      { needsSave, save: () => performSaveRef.current() },
      active,
    );

    const pathRef = useRef(path);
    pathRef.current = path;

    const pendingLineRef = useRef<number | null>(null);
    const statusRef = useRef(doc.status);
    statusRef.current = doc.status;
    const readyDocSize = doc.status === "ready" ? doc.size : null;

    const applyPendingGoto = useCallback(() => {
      const view = cmRef.current?.view;
      const line = pendingLineRef.current;
      if (!view || line == null || statusRef.current !== "ready") return;
      const target = Math.max(1, Math.min(line, view.state.doc.lines));
      const at = view.state.doc.line(target).from;
      view.dispatch({
        selection: { anchor: at },
        effects: EditorView.scrollIntoView(at, { y: "center" }),
      });
      view.focus();
      pendingLineRef.current = null;
    }, []);

    useEffect(() => {
      if (doc.status === "ready") applyPendingGoto();
    }, [doc.status, applyPendingGoto]);

    // A card's file on the phone, or `null` (`cardFileView.ts`).
    const full = useCardFileFull();
    // Read once, as the extensions are built once: a card's file is built
    // to be read, every other editor to be edited; Edit changes it after.
    const startsEditable = useRef(full === null).current;
    const extensions = useMemo(
      () => [
        editCompartment.of(editable(startsEditable)),
        // basicSetup is added before user extensions by @uiw/react-codemirror,
        // so we must elevate vim's precedence to win the keymap.
        vimCompartment.of(
          usePreferencesStore.getState().vimMode ? Prec.highest(vim()) : [],
        ),
        wrapCompartment.of(
          usePreferencesStore.getState().editorWordWrap
            ? EditorView.lineWrapping
            : [],
        ),
        vimHandlersExtension(() => ({
          save: () => {
            void performSaveRef.current();
          },
          close: () => onCloseRef.current?.(),
        })),
        ...buildSharedExtensions(),
        findMarks,
        FIND_ROOM,
        indentCompartment.of(DEFAULT_INDENT),
        languageCompartment.of([]),
        lspCompartment.of([]),
        diagnosticsReporter(() => pathRef.current),
        // Before inlineCompletion so an open popup wins Tab over the ghost.
        Prec.highest(keymap.of([{ key: "Tab", run: acceptCompletion }])),
        inlineCompletion({
          getPrefs: () => {
            const s = usePreferencesStore.getState();
            const p = s.autocompleteProvider;
            // autocompleteModelId holds the compat- id of the chosen endpoint.
            const compatEp =
              p === "openai-compatible"
                ? s.customEndpoints.find(
                    (e) =>
                      e.id === endpointIdFromCompatModel(s.autocompleteModelId),
                  )
                : undefined;
            const modelId =
              p === "lmstudio"
                ? s.lmstudioModelId
                : p === "mlx"
                  ? s.mlxModelId
                  : p === "ollama"
                    ? s.ollamaModelId
                    : p === "openai-compatible"
                      ? (compatEp?.modelId ?? "")
                      : p === "openrouter"
                        ? s.openrouterModelId
                        : s.autocompleteModelId;
            return {
              // The setting lives with the in-app chat; while that is off, a
              // saved "on" must not start direct model calls nobody can see.
              enabled: AI_CHAT_ON_THIS_BUILD && s.autocompleteEnabled,
              trigger: s.autocompleteTrigger,
              provider: p,
              modelId,
              apiKey: apiKeyRef.current,
              lmstudioBaseURL: s.lmstudioBaseURL,
              mlxBaseURL: s.mlxBaseURL,
              ollamaBaseURL: s.ollamaBaseURL,
              openaiCompatibleBaseURL:
                compatEp?.baseURL ?? s.openaiCompatibleBaseURL,
            };
          },
          getPath: () => pathRef.current,
          getLanguage: () => languageRef.current,
        }),
        // Save is the app-level `editor.save` shortcut, so a rebind reaches
        // the editor too and one keypress saves once.
        keymap.of([{ key: "Ctrl-g", run: gotoLine }]),
        // Named by its file: unnamed, a screen reader gave the whole text as
        // the name of the box it is typed in.
        // Its tab stop said outright: a text box already takes one, but a
        // checker reading only `tabindex` then found nothing focusable in
        // the region that scrolls it.
        EditorView.contentAttributes.of(() => ({
          "aria-label": pathRef.current.split(/[\\/]/).pop() ?? "",
          tabindex: "0",
        })),
      ],
      // A ref object, and a value read once, never change: this builds once.
      [apiKeyRef, startsEditable],
    );

    useEffect(() => {
      const view = cmRef.current?.view;
      if (!view) return;
      view.dispatch({
        effects: vimCompartment.reconfigure(vimMode ? Prec.highest(vim()) : []),
      });
    }, [vimMode]);

    useEffect(() => {
      const view = cmRef.current?.view;
      if (!view) return;
      view.dispatch({
        effects: wrapCompartment.reconfigure(
          editorWordWrap ? EditorView.lineWrapping : [],
        ),
      });
    }, [editorWordWrap]);

    useEffect(() => {
      if (doc.status !== "ready") return;
      const view = cmRef.current?.view;
      if (!view) return;
      view.dispatch({
        effects: indentCompartment.reconfigure(
          indentExtension(detectIndentUnit(doc.content)),
        ),
      });
    }, [doc]);

    const lspExt = useLspExtension(path, langId, doc.status === "ready");
    useEffect(() => {
      lspActiveRef.current = lspExt !== null;
      const view = cmRef.current?.view;
      if (!view) return;
      view.dispatch({
        effects: lspCompartment.reconfigure(lspExt ?? []),
      });
    }, [lspExt]);

    useEffect(
      () => () => useDiagnosticsStore.getState().report(pathRef.current, null),
      [],
    );

    // Warm the language chunk while the file is still being read; the
    // ready-gated effect below then resolves from cache.
    useEffect(() => {
      const resolvePath = overrideLanguage ? `dummy.${overrideLanguage}` : path;
      void resolveLanguage(resolvePath).catch(() => {});
    }, [path, overrideLanguage]);

    useEffect(() => {
      const ext =
        overrideLanguage || (path.split(".").pop()?.toLowerCase() ?? null);
      languageRef.current = ext;
      if (doc.status !== "ready") return;
      if (readyDocSize !== null && readyDocSize > SYNTAX_MAX_BYTES) {
        setLangId(null);
        const view = cmRef.current?.view;
        view?.dispatch({ effects: languageCompartment.reconfigure([]) });
        return;
      }
      let cancelled = false;
      const resolve = async (): Promise<LanguageResult> => {
        const resolvePath = overrideLanguage
          ? `dummy.${overrideLanguage}`
          : path;
        return (
          (await resolveLanguage(resolvePath)) ?? { ext: [], name: "", id: "" }
        );
      };
      void resolve().then((result) => {
        if (cancelled) return;
        if (result.id) languageRef.current = result.id;
        setLangId(result.id || ext);
        const view = cmRef.current?.view;
        if (!view) return;
        view.dispatch({
          effects: languageCompartment.reconfigure(result.ext),
        });
      });
      return () => {
        cancelled = true;
      };
    }, [path, doc.status, readyDocSize, overrideLanguage]);

    useImperativeHandle(
      ref,
      () => ({
        setQuery: (q: string) => {
          const view = cmRef.current?.view;
          if (!view) return;
          view.dispatch({
            effects: setSearchQuery.of(
              new SearchQuery({ search: q, caseSensitive: false }),
            ),
          });
          if (q) findNext(view);
        },
        findNext: () => {
          const view = cmRef.current?.view;
          if (view) findNext(view);
        },
        findPrevious: () => {
          const view = cmRef.current?.view;
          if (view) findPrevious(view);
        },
        clearQuery: () => {
          const view = cmRef.current?.view;
          if (!view) return;
          view.dispatch({
            effects: setSearchQuery.of(new SearchQuery({ search: "" })),
          });
        },
        openSearch: () => {
          const view = cmRef.current?.view;
          if (view) openSearchPanel(view);
        },
        focus: () => {
          cmRef.current?.view?.focus();
        },
        getSelection: () => {
          const view = cmRef.current?.view;
          if (!view) return null;
          const { from, to } = view.state.selection.main;
          if (from === to) return null;
          return view.state.sliceDoc(from, to);
        },
        getPath: () => path,
        reload: () => reloadRef.current(),
        gotoLine: (line: number) => {
          pendingLineRef.current = line;
          applyPendingGoto();
        },
        undo: () => {
          const view = cmRef.current?.view;
          if (view) undo(view);
        },
        redo: () => {
          const view = cmRef.current?.view;
          if (view) redo(view);
        },
        triggerAiComplete: () => {
          const view = cmRef.current?.view;
          if (view) triggerInlineCompletion(view);
        },
        triggerCodeComplete: () => {
          const view = cmRef.current?.view;
          if (!view) return;
          view.focus();
          startCompletion(view);
        },
        save: () => performSaveRef.current(),
      }),
      [path, applyPendingGoto],
    );

    // The editor's own shortcuts are chords a phone's keyboard cannot press.
    // The one bar above the keyboard holds them as marks, beside its key that
    // hides the keyboard; the file's name is at the top of the screen.
    const declareKeys = useKeyboardKeys([
      {
        id: "save",
        label: "Save",
        icon: FloppyDiskIcon,
        // A key that does nothing when pressed says so before it is pressed.
        disabled: !dirty,
        run: () => void performSaveRef.current(),
      },
      {
        id: "undo",
        label: "Undo",
        icon: UndoIcon,
        disabled: !history.undo,
        run: () => {
          const view = cmRef.current?.view;
          if (view) undo(view);
        },
      },
      {
        id: "redo",
        label: "Redo",
        icon: RedoIcon,
        disabled: !history.redo,
        run: () => {
          const view = cmRef.current?.view;
          if (view) redo(view);
        },
      },
    ]);
    const autoSaveContainer = focusAutoSave.containerRef;
    const attachContainer = useCallback(
      (el: HTMLDivElement | null) => {
        autoSaveContainer(el);
        declareKeys(el);
      },
      [autoSaveContainer, declareKeys],
    );

    // A card's file on the phone: its words zoom by pinch and it can be
    // searched from the controls a tap shows (DL-677 items 2 and 5).
    const inCardFile = full !== null;
    const [zoomHost, setZoomHost] = useState<HTMLElement | null>(null);
    // Stable, so React hands it the editor once rather than on every render.
    const attachEditor = useCallback((r: ReactCodeMirrorRef | null) => {
      cmRef.current = r;
      setZoomHost(r?.editor ?? null);
    }, []);
    const { level: textZoom, gestures: textGestures } = useViewZoom(
      inCardFile ? zoomHost : null,
      clampTextZoom,
    );
    // The pinch alone; the code draws at the size the settings give times
    // it (`EDITOR_ZOOM_VAR`), so a new setting shows at once. Only in a
    // card's file: every other editor draws at the setting itself.
    useEffect(() => {
      if (zoomHost === null) return;
      if (!inCardFile) {
        zoomHost.style.removeProperty(EDITOR_ZOOM_VAR);
        return;
      }
      zoomHost.style.setProperty(EDITOR_ZOOM_VAR, String(textZoom));
      cmRef.current?.view?.requestMeasure();
    }, [zoomHost, textZoom, inCardFile]);
    const finder = useMemo(() => codeFinder(() => cmRef.current?.view), []);

    const media = mediaKindOf(path, useLinkedFile(path));
    // A card's file opens to be read; Edit in its controls makes it editable.
    const editing = useOfferEdit(
      inCardFile && media !== "pdf" && doc.status === "ready",
    );
    const wasEditing = useRef(editing);
    // Edit and Done change the code's size (a field is drawn at the phone's
    // floor for fields, `phoneInputs.css`), so the line at the top would
    // become another; the first line read under the controls is put back
    // there. Read in a layout effect, before the editor measures the new
    // size: its line heights are still those of the code being read.
    // biome-ignore lint/correctness/useExhaustiveDependencies: runs again once the editor exists, as the view is read off a ref
    useLayoutEffect(() => {
      const view = cmRef.current?.view;
      if (!view) return;
      const turned = inCardFile && editing !== wasEditing.current;
      const covered = turned ? coveredByControls(view) : 0;
      const reading = turned ? firstLineInView(view, covered) : null;
      view.dispatch({
        effects: editCompartment.reconfigure(editable(editing)),
      });
      if (reading !== null) {
        view.dispatch({
          // The caret starts on the line being read: left where it was, it
          // could be far off screen, and the field taking focus scrolls to it
          // (seen on the simulator).
          ...(editing ? { selection: { anchor: reading } } : {}),
          effects: EditorView.scrollIntoView(reading, {
            y: "start",
            yMargin: covered,
          }),
        });
      }
      // Edit is pressed to type: the caret and the keyboard come with it.
      // Focus a tap left on the words is moved off and back, so the bar over
      // the keyboard sees a field take focus. Done puts the keyboard away.
      if (editing && !wasEditing.current && inCardFile) {
        view.contentDOM.blur();
        view.focus();
      }
      if (!editing && wasEditing.current) view.contentDOM.blur();
      wasEditing.current = editing;
    }, [editing, inCardFile, zoomHost]);
    // Only words shown in the editor are searched here; a picture or a PDF
    // shown in its place offers its own search, or none.
    useOfferFinder(
      full !== null && media !== "pdf" && doc.status === "ready"
        ? finder
        : null,
    );
    // A PDF is shown as pages whatever its bytes read as: one written in
    // plain ASCII reads back as text, and its source is no use to a reader.
    if (media === "pdf") return <MediaView path={path} kind="pdf" />;
    if (doc.status === "loading") {
      return (
        <div className="flex h-full items-center justify-center text-body text-muted-foreground">
          Loading…
        </div>
      );
    }
    if (doc.status === "error") {
      return (
        <div className="flex h-full min-h-0 flex-col">
          {draft.offer ? (
            <DraftOffer
              savedAt={draft.offer.savedAt}
              unopened
              busy={creating}
              onRestore={draft.restore}
              onSaveAsNew={() => void saveDraftAsNew()}
              onDiscard={draft.discard}
            />
          ) : null}
          <div className="flex flex-1 items-center justify-center p-4">
            <Alert variant="destructive" data-tone="error" className="max-w-md">
              <AlertTitle>Can't open this file</AlertTitle>
              <AlertDescription>
                <ReadRefusal message={doc.message} />
              </AlertDescription>
            </Alert>
          </div>
        </div>
      );
    }
    if (doc.status === "binary" || doc.status === "toolarge") {
      if (media !== null) return <MediaView path={path} kind={media} />;

      const canForce =
        doc.status === "toolarge" && doc.size <= FORCE_READ_LIMIT;
      return (
        <div className="flex h-full flex-col items-center justify-center gap-1 px-6 text-center">
          <div className="text-section text-foreground">
            {doc.status === "binary" ? "Binary file" : "File too large"}
          </div>
          <div className="text-body text-muted-foreground">
            {formatBytes(doc.size)} ·{" "}
            {canForce ? "syntax features disabled" : "preview not supported"}
          </div>
          {canForce && (
            <button
              type="button"
              onClick={openAnyway}
              className="mt-2 rounded-md border border-border bg-muted/60 px-3 py-1 text-label text-foreground hover:bg-accent"
            >
              Open anyway
            </button>
          )}
        </div>
      );
    }

    return (
      <div
        className="flex h-full min-h-0 flex-col"
        ref={attachContainer}
        // A card's file opened to be read is no field: the phone's 16 px floor
        // for fields (`phoneInputs.css`) is not for it.
        data-card-file-reading={inCardFile && !editing ? "" : undefined}
        // Its gutter stays over the code as a pinch widens it (`globals.css`).
        data-card-file-text={inCardFile ? "" : undefined}
        style={
          full === null
            ? undefined
            : {
                // Below the phone's status bar and above its home bar; two
                // fingers pinch the code, one scrolls it.
                paddingTop: "var(--safe-top, 0px)",
                paddingBottom: "var(--safe-bottom, 0px)",
                touchAction: "pan-x pan-y",
              }
        }
      >
        {draft.offer ? (
          <DraftOffer
            savedAt={draft.offer.savedAt}
            unopened={false}
            onRestore={draft.restore}
            onSaveAsNew={() => void saveDraftAsNew()}
            onDiscard={draft.discard}
          />
        ) : null}
        <CodeMirror
          ref={attachEditor}
          value={doc.content}
          onChange={handleChange}
          onUpdate={handleUpdate}
          theme={themeExt}
          extensions={extensions}
          height="100%"
          // A pinch is the code's own, inside the editor's scroller too: a
          // region that scrolls starts its touch rules afresh, so the rule
          // on the box around it would not reach there (seen on iOS).
          className={
            full === null
              ? "flex-1 min-h-0 overflow-hidden"
              : "flex-1 min-h-0 overflow-hidden [&_.cm-scroller]:[touch-action:pan-x_pan-y]"
          }
          data-text-zoom={Math.round(textZoom * 100)}
          {...(full === null ? {} : textGestures)}
          basicSetup={{
            lineNumbers: true,
            highlightActiveLineGutter: true,
            foldGutter: true,
            bracketMatching: true,
            closeBrackets: true,
            autocompletion: true,
            highlightActiveLine: true,
            highlightSelectionMatches: true,
            searchKeymap: true,
          }}
        />
      </div>
    );
  }),
);
