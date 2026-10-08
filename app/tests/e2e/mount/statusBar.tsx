/**
 * The desktop's status bar along the bottom of the window, as the app draws it
 * under a terminal or an editor, with a deep folder or file open. For a spec to
 * measure in a real browser at the window widths a person uses. The folder's
 * own subfolders are the desktop's answer, given here in its place.
 *
 * Served by Vite as source, as `terminalOwner.tsx` is.
 */
import { StatusBar } from "@/modules/statusbar";
import { createRoot } from "react-dom/client";

type Invoke = (cmd: string, args?: unknown) => Promise<unknown>;

export function mountStatusBar(options: {
  cwd?: string | null;
  filePath?: string | null;
  home: string;
}): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) =>
    cmd === "list_subdirs" ? ["components", "lib"] : rest(cmd, args);

  const host = document.createElement("div");
  host.setAttribute("data-testid", "status-host");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    display: "flex",
    flexDirection: "column",
    justifyContent: "flex-end",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(
    <StatusBar
      cwd={options.cwd ?? null}
      filePath={options.filePath ?? null}
      home={options.home}
      onCd={() => {}}
      onWorkspaceChange={() => {}}
      onOpenMini={() => {}}
      hasComposer={false}
      privateActive={false}
    />,
  );
}
