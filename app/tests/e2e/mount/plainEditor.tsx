/**
 * The desktop's editor stack with one code file open, as any file opens: no
 * card around it and none of the phone's styles, for a spec to read what the
 * desktop draws. The desktop's file read answers the one file.
 *
 * Served by Vite as source, as `cardFiles.tsx` is.
 */
import { EditorStack } from "@/modules/editor/EditorStack";
import type { Tab } from "@/modules/tabs";
import { ThemeProvider } from "@/modules/theme";
import { createRoot } from "react-dom/client";

type Invoke = (cmd: string, args?: unknown) => Promise<unknown>;

const PATH = "/project/plain.ts";
const CODE =
  'export function plain(name: string): string {\n  return "plain " + name;\n}\n';

export function mountPlainEditor(): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) => {
    const path = String((args as { path?: unknown } | undefined)?.path);
    if (cmd !== "fs_read_file" || path !== PATH) return rest(cmd, args);
    return {
      kind: "text",
      content: CODE,
      size: CODE.length,
      mtime: 0,
      version: "v1",
    };
  };
  const tab: Tab = {
    id: 1,
    kind: "editor",
    spaceId: "s",
    title: "plain.ts",
    path: PATH,
    dirty: false,
    preview: false,
  };
  const host = document.createElement("div");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "100",
    background: "var(--background)",
    padding: "8px",
  });
  document.body.append(host);
  createRoot(host).render(
    <ThemeProvider>
      <EditorStack
        tabs={[tab]}
        activeId={1}
        onDirtyChange={() => {}}
        registerHandle={() => {}}
        onCloseTab={() => {}}
        onSetMarkdownView={() => {}}
      />
    </ThemeProvider>,
  );
}
