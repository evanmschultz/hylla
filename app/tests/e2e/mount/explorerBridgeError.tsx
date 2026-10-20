import { FileExplorer } from "@/modules/explorer/FileExplorer";
import { createRoot } from "react-dom/client";
import { Toaster } from "sonner";

export function mountExplorerBridgeError() {
  const host = document.createElement("main");
  host.setAttribute("data-testid", "explorer-bridge-error");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    background: "var(--background)",
    zIndex: "50",
  });
  document.body.append(host);
  createRoot(host).render(
    <>
      <FileExplorer rootPath="/fixture" onOpenFile={() => {}} />
      <Toaster
        theme={
          document.documentElement.classList.contains("dark") ? "dark" : "light"
        }
      />
    </>,
  );
}
