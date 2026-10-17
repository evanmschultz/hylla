/**
 * The phone's Files panel and its file editor, for a spec to lay out and
 * drive in a real browser: the app's own drawer, list, search, editor, status
 * strip and bar above the keyboard, with the one left-edge swipe the phone
 * installs. The phone build's own page needs a paired desktop; here the
 * desktop's file commands are answered at that boundary by the same folder
 * tree the unit tests use (`fsBoundary.test-support.ts`), whose reply shapes
 * the real-app tier checks against the desktop.
 *
 * Served by Vite as source, as `phoneNav.tsx` is.
 */
import "@/mobile/phoneInputs.css";
import { WorkspaceLayout } from "@/app/WorkspaceLayout";
import { useBackSwipe } from "@/lib/back";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { DraftOffer } from "@/modules/editor/DraftOffer";
import { EditorPane } from "@/modules/editor/EditorPane";
import { EditorStack } from "@/modules/editor/EditorStack";
import { linkFile } from "@/modules/editor/lib/linkedFiles";
import { FileExplorer } from "@/modules/explorer/FileExplorer";
import {
  FakeDisk,
  type FakeEntry,
} from "@/modules/explorer/fsBoundary.test-support";
import { PhoneDrawer } from "@/modules/sidebar/PhoneDrawer";
import {
  type HyllaSidebarPanel,
  SIDEBAR_PANELS,
  type SidebarPanelContext,
} from "@/modules/sidebar/panels";
import { StatusBar } from "@/modules/statusbar";
import { ThemeProvider } from "@/modules/theme";
import { createRef, useState } from "react";
import { createRoot } from "react-dom/client";

declare global {
  interface Window {
    /** What a tap handed back to the app, in order. */
    __phoneFiles: string[];
  }
}

type Invoke = (cmd: string, args?: unknown) => Promise<unknown>;

const dir = (name: string): FakeEntry => ({ name, kind: "dir" });
const file = (name: string): FakeEntry => ({ name, kind: "file" });

const ROOT = "/walk";
const LONG_FILE = "a-rather-long-file-name-for-search-hits.txt";
const LONG_FOLDER = "a-very-long-folder-name-that-will-not-fit";
const PROTECTED = "Pics.photoslibrary";

const DISK = new FakeDisk({
  "/walk": [dir("fxc"), dir("src"), file("README.md")],
  "/walk/fxc": [dir("zeta")],
  // More than a phone's panel shows at once, so a search's list must scroll.
  "/walk/fxc/zeta": [
    dir(LONG_FOLDER),
    file("z.txt"),
    ...Array.from({ length: 16 }, (_, i) =>
      file(`zt-${String(i).padStart(2, "0")}.txt`),
    ),
  ],
  [`/walk/fxc/zeta/${LONG_FOLDER}`]: [
    file(LONG_FILE),
    // A guarded folder deep enough that its path outruns the panel.
    { name: PROTECTED, kind: "dir", protected: true },
  ],
  "/walk/src": [dir("lib"), file("main.ts")],
  "/walk/src/lib": [dir("deep"), file("util.ts")],
  "/walk/src/lib/deep": [file("x.ts")],
});

const FILES: Record<string, string> = { [`${ROOT}/notes.txt`]: "deep file\n" };

/** The desktop's file commands, answered from `DISK` and `FILES`. */
function answerDesktopFiles(): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    if (cmd === "fs_read_file") {
      // A linked picture is on the desktop's disk too, and reads as binary.
      if (String(a.path) === `${ROOT}/${LINKED.image.name}`) {
        return { kind: "binary", size: 0 };
      }
      const content = FILES[String(a.path)];
      if (content === undefined) throw "No such file or directory (os error 2)";
      return {
        kind: "text",
        content,
        size: content.length,
        mtime: 0,
        version: "v1",
      };
    }
    if (cmd === "fs_write_file") {
      FILES[String(a.path)] = String(a.content);
      window.__phoneFiles.push(`saved ${String(a.path)}`);
      return { status: "saved", mtime: 1, version: "v2" };
    }
    if (cmd === "fs_rename") {
      DISK.rename(String(a.from), String(a.to));
      window.__phoneFiles.push(`moved ${String(a.from)} to ${String(a.to)}`);
      return null;
    }
    const answer = DISK.handle(cmd, args);
    return answer === undefined ? rest(cmd, args) : answer;
  };
}

// The layout's docked sidebars; the phone never draws them.
const unused = {
  panelRef: createRef<never>(),
  defaultSize: "0px",
  minPx: 0,
  maxSize: "0px",
  collapsedSize: 0,
  onResize: () => {},
  onSizedByPerson: () => {},
  wantedPx: () => 0,
  openByPerson: () => false,
  content: null,
};

const note = (what: string) => window.__phoneFiles.push(what);

/** The other panels draw only their name; Files is the real list. */
const PANELS: HyllaSidebarPanel[] = SIDEBAR_PANELS.map((p) =>
  p.id === "explorer"
    ? {
        ...p,
        render: () => (
          <FileExplorer
            rootPath={ROOT}
            drill
            onOpenFile={(path) => note(`open ${path}`)}
          />
        ),
      }
    : {
        ...p,
        badge: undefined,
        render: () => <p className="p-3 text-sm">{`${p.label} panel`}</p>,
      },
);

function Files() {
  const [open, setOpen] = useState(true);
  useBackSwipe(true);
  return (
    <div
      data-testid="phone-files"
      style={{ display: "flex", flexDirection: "column", height: "100%" }}
    >
      <main style={{ flex: 1, minHeight: 0, display: "flex" }}>
        <WorkspaceLayout
          compact
          drawerOpen={open}
          onDrawerOpenChange={(o) => {
            note(o ? "drawer open" : "drawer shut");
            setOpen(o);
          }}
          docked={[
            { id: "a", ...unused },
            { id: "b", ...unused },
          ]}
          drawer={
            <PhoneDrawer
              primary={{
                panels: PANELS.filter((p) => p.group === "primary"),
                activeView: "explorer",
              }}
              secondary={{
                panels: PANELS.filter((p) => p.group === "secondary"),
                activeView: null,
              }}
              ctx={{} as SidebarPanelContext}
              pick="explorer"
              onPick={() => {}}
              onSelectView={() => {}}
            />
          }
          workspace={<div data-testid="phone-screen">screen</div>}
        />
      </main>
      {/* The phone's shell draws the bar above the keyboard for every field. */}
      <KeyboardBar />
    </div>
  );
}

function Editor() {
  const [dirty, setDirty] = useState(false);
  return (
    <div
      data-testid="phone-editor"
      style={{ display: "flex", flexDirection: "column", height: "100%" }}
    >
      <header className="flex h-11 shrink-0 items-center px-3 text-sm">
        notes.txt
      </header>
      <div className="min-h-0 flex-1">
        <EditorPane path={`${ROOT}/notes.txt`} onDirtyChange={setDirty} />
      </div>
      <StatusBar
        compact
        cwd={ROOT}
        filePath={`${ROOT}/notes.txt`}
        home={null}
        onCd={() => {}}
        onWorkspaceChange={() => {}}
        onOpenMini={() => {}}
        hasComposer={false}
        privateActive={false}
        saveDirty={dirty}
        onSave={() => note("strip save")}
      />
      <KeyboardBar />
    </div>
  );
}

/** A tracked fixture file, read as a card's link reads it. */
export function fixture(name: string): () => Promise<ArrayBuffer> {
  return () =>
    fetch(`/tests/e2e/fixtures/${name}`).then((r) => {
      if (!r.ok) throw new Error(`fixture: ${r.status}`);
      return r.arrayBuffer();
    });
}

/**
 * A PNG the size of a phone's full-page screenshot (1170 x 3174), drawn on
 * the page at test time: a screenshot is never committed. Numbered bands, so
 * a picture of a zoom or a pan shows where it landed.
 */
export async function tallPicture(): Promise<ArrayBuffer> {
  const canvas = document.createElement("canvas");
  canvas.width = 1170;
  canvas.height = 3174;
  const g = canvas.getContext("2d");
  if (!g) throw new Error("fixture: the page has no 2D canvas");
  // 23 whole bands, so the picture's last edge is a band's edge.
  const band = canvas.height / 23;
  g.font = "56px sans-serif";
  for (let row = 0; row < 23; row++) {
    g.fillStyle = row % 2 === 0 ? "#f4f6fa" : "#d9e2f0";
    g.fillRect(0, row * band, canvas.width, band);
    g.fillStyle = "#1b2433";
    g.fillText(`Row ${row + 1}`, 56, row * band + 89);
    g.fillRect(canvas.width - 176, row * band + 41, 120, 56);
  }
  const blob = await new Promise<Blob | null>((done) =>
    canvas.toBlob(done, "image/png"),
  );
  if (!blob) throw new Error("fixture: the canvas made no PNG");
  return blob.arrayBuffer();
}

/** Files a card links, by name, and where each one's bytes come from. */
const LINKED = {
  pdf: {
    name: "twelve-pages.pdf",
    mediaType: "application/pdf",
    read: fixture("twelve-pages.pdf"),
  },
  image: {
    name: "tall-picture.png",
    mediaType: "image/png",
    read: tallPicture,
  },
} as const;

/**
 * A file a card links, open in the app's own editor stack, as a tap on it
 * opens one on the phone: its bytes come by the link.
 */
function Linked({ what }: { what: keyof typeof LINKED }) {
  const { name } = LINKED[what];
  return (
    <div
      data-testid={`phone-${what}`}
      style={{ display: "flex", flexDirection: "column", height: "100%" }}
    >
      <header className="flex h-11 shrink-0 items-center px-3 text-sm">
        {name}
      </header>
      <div className="min-h-0 flex-1">
        <EditorStack
          tabs={[
            {
              id: 1,
              kind: "editor",
              spaceId: "s",
              title: name,
              path: `${ROOT}/${name}`,
              dirty: false,
              preview: false,
            },
          ]}
          activeId={1}
          onDirtyChange={() => {}}
          registerHandle={() => {}}
          onCloseTab={() => {}}
          onSetMarkdownView={() => {}}
        />
      </div>
    </div>
  );
}

/**
 * The offer of edits the phone kept, as the editor draws it above a file it
 * opened and above one it could not open. The editor makes the offer only in
 * the phone build, which this page is not, so the offer is drawn by itself.
 */
function Draft() {
  const at = new Date(2026, 9, 5, 9, 30).getTime();
  return (
    <div
      data-testid="phone-draft"
      style={{ display: "flex", flexDirection: "column", height: "100%" }}
    >
      <DraftOffer
        savedAt={at}
        unopened
        onRestore={() => note("restore")}
        onSaveAsNew={() => note("save as new")}
        onDiscard={() => note("discard unopened")}
      />
      <p className="px-6 py-4 text-center text-xs text-destructive">
        No such file or directory (os error 2)
      </p>
      <DraftOffer
        savedAt={at}
        unopened={false}
        onRestore={() => note("restore")}
        onSaveAsNew={() => note("save as new")}
        onDiscard={() => note("discard opened")}
      />
    </div>
  );
}

/**
 * Mounts the Files drawer, open, the editor, or a linked PDF or picture,
 * over the page.
 */
export function mountPhoneFiles(
  what: "files" | "editor" | "pdf" | "image" | "draft",
): void {
  window.__phoneFiles = [];
  answerDesktopFiles();
  for (const { name, mediaType, read } of Object.values(LINKED)) {
    linkFile(`${ROOT}/${name}`, { mediaType, read });
  }
  const host = document.createElement("div");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "1",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(
    <ThemeProvider>
      {what === "files" ? (
        <Files />
      ) : what === "editor" ? (
        <Editor />
      ) : what === "draft" ? (
        <Draft />
      ) : (
        <Linked what={what} />
      )}
    </ThemeProvider>,
  );
}
