import { usePreferencesStore } from "@/modules/settings/preferences";
import { useEffect } from "react";

/** Loads the main window's settings as it starts, and keeps them in step. */
export function usePreferencesBoot(): void {
  const init = usePreferencesStore((s) => s.init);
  useEffect(() => {
    void init();
  }, [init]);
}
