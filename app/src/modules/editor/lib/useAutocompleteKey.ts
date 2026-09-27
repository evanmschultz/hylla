import { endpointIdFromCompatModel } from "@/modules/ai/config";
import {
  getCustomEndpointKey,
  getKey,
  reportKeyringError,
} from "@/modules/ai/lib/keyring";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { onKeysChanged } from "@/modules/settings/store";
import { type RefObject, useEffect, useRef } from "react";

const LOCAL_PROVIDERS = new Set(["lmstudio", "mlx", "ollama"]);

async function readAutocompleteKey(): Promise<string | null> {
  const s = usePreferencesStore.getState();
  const provider = s.autocompleteProvider;
  if (LOCAL_PROVIDERS.has(provider)) return null;
  // OpenAI-compatible keys live in a per-endpoint keyring slot.
  if (provider === "openai-compatible") {
    const eid = endpointIdFromCompatModel(s.autocompleteModelId);
    return eid ? getCustomEndpointKey(eid) : null;
  }
  return getKey(provider);
}

/**
 * The API key inline autocomplete sends, re-read when the provider, the model
 * or any saved key changes.
 *
 * Emptied the moment a re-read starts and filled only by the newest one: the
 * key held before belongs to whatever provider was chosen before, and sending
 * it to the new one hands a secret to the wrong service. A failed read leaves
 * it empty and is reported, never swallowed.
 */
export function useAutocompleteKey(): RefObject<string | null> {
  const apiKeyRef = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    let latest = 0;
    const refresh = () => {
      const mine = ++latest;
      apiKeyRef.current = null;
      readAutocompleteKey().then(
        (key) => {
          if (!cancelled && mine === latest) apiKeyRef.current = key;
        },
        (error: unknown) => {
          if (!cancelled) reportKeyringError(error);
        },
      );
    };
    refresh();
    let unlistenKeys: (() => void) | undefined;
    void onKeysChanged(refresh).then((un) => {
      if (cancelled) un();
      else unlistenKeys = un;
    });
    const unsubPrefs = usePreferencesStore.subscribe((state, prev) => {
      if (
        state.autocompleteProvider !== prev.autocompleteProvider ||
        state.autocompleteModelId !== prev.autocompleteModelId
      ) {
        refresh();
      }
    });
    return () => {
      cancelled = true;
      unlistenKeys?.();
      unsubPrefs();
    };
  }, []);

  return apiKeyRef;
}
