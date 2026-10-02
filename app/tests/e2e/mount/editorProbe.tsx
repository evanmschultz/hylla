/**
 * The code editor's own extension set, mounted over a page of the running
 * app. Opening a file needs a workspace, which this tier has none of; the
 * extensions, and the root the app writes its font variables on, are the
 * real ones. Served by Vite as source, so it shares the app's modules.
 */
import { buildSharedExtensions } from "@/modules/editor/lib/extensions";
import { EditorView } from "@codemirror/view";

export function mountEditorProbe(): void {
  const host = document.createElement("div");
  host.setAttribute("data-testid", "font-probe-editor");
  Object.assign(host.style, {
    position: "fixed",
    right: "8px",
    bottom: "40px",
    width: "320px",
    height: "120px",
    zIndex: "50",
    background: "var(--background)",
  });
  document.body.append(host);
  new EditorView({
    parent: host,
    doc: "fn main() {}\n",
    extensions: [...buildSharedExtensions()],
  });
}
