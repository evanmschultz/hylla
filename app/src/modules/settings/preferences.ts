import { create } from "zustand";
import { LOCAL_KEYS, readLocal, removeLocal } from "@/lib/storageNames";
import {
  DEFAULT_PREFERENCES,
  loadPreferences,
  onPreferencesChange,
  type Preferences,
} from "./store";
import { withoutFault } from "./updates";

type State = Preferences & {
  hydrated: boolean;
  /** Subscribe & hydrate. Idempotent — safe to call from multiple windows. */
  init: () => Promise<void>;
};

let initPromise: Promise<void> | null = null;

const FAST_BG_KIND_KEY = LOCAL_KEYS.backgroundKind;
const FAST_BG_IMAGE_ID_KEY = LOCAL_KEYS.backgroundImage;

function mirrorBgFastPath(
  kind: Preferences["backgroundKind"],
  imageId: Preferences["backgroundImageId"],
): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(FAST_BG_KIND_KEY, kind);
    if (imageId) window.localStorage.setItem(FAST_BG_IMAGE_ID_KEY, imageId);
    else removeLocal(FAST_BG_IMAGE_ID_KEY);
  } catch {
    /* ignore */
  }
}

export function readBgFastPath(): {
  active: boolean;
  imageId: string | null;
} {
  if (typeof window === "undefined") return { active: false, imageId: null };
  try {
    const kind = readLocal(FAST_BG_KIND_KEY);
    const imageId = readLocal(FAST_BG_IMAGE_ID_KEY);
    return { active: kind === "image" && !!imageId, imageId };
  } catch {
    return { active: false, imageId: null };
  }
}

export const usePreferencesStore = create<State>((set) => ({
  ...DEFAULT_PREFERENCES,
  hydrated: false,
  init: () => {
    if (initPromise) return initPromise;
    initPromise = (async () => {
      try {
        const prefs = await loadPreferences();
        set({ ...prefs, hydrated: true });
        mirrorBgFastPath(prefs.backgroundKind, prefs.backgroundImageId);
        void onPreferencesChange((key, value) => {
          set({ [key]: value } as Partial<State>);
          // Only a declared value is ever written, so a write ends its fault.
          const faults = usePreferencesStore.getState().updateFaults;
          const cleared = withoutFault(faults, key);
          if (cleared !== faults) set({ updateFaults: cleared });
          if (key === "terminalReplayRingBytes") {
            set({ terminalReplayRingFault: null });
          }
          if (key === "phoneTextSizeMax") {
            set({ phoneTextSizeMaxFault: null });
          }
          if (key === "backgroundKind" || key === "backgroundImageId") {
            const s = usePreferencesStore.getState();
            mirrorBgFastPath(s.backgroundKind, s.backgroundImageId);
          }
        });
      } catch (e) {
        initPromise = null;
        throw e;
      }
    })();
    return initPromise;
  },
}));
