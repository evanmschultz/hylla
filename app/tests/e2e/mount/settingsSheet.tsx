/**
 * The phone's settings, as its sheet hosts them: the embedded settings app
 * filling the screen. The phone build's own page needs a paired desktop; this
 * mounts the same component over a page of the app, whose stylesheet lays it
 * out. Served by Vite as source.
 */
import type { SettingsTab } from "@/modules/settings/openSettingsWindow";
import { ThemeProvider } from "@/modules/theme";
import { SettingsApp } from "@/settings/SettingsApp";
import { createRoot } from "react-dom/client";

export function mountSettingsSheet(tab: SettingsTab): void {
  const page = document.getElementById("settings-root");
  if (page === null) throw new Error("not the settings page");
  page.style.display = "none";
  const host = document.createElement("div");
  host.setAttribute("data-testid", "phone-settings");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    display: "flex",
    flexDirection: "column",
  });
  document.body.append(host);
  // Inside the app's theme, as the phone's sheet is.
  createRoot(host).render(
    <ThemeProvider>
      <SettingsApp embedded initialTab={tab} />
    </ThemeProvider>,
  );
}
