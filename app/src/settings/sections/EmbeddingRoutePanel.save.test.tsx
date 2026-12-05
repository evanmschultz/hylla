// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { EmbeddingRoutePanel } from "./EmbeddingRoutePanel";
import { type Answer, settingsHost } from "./settingsHost.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  // jsdom lays out nothing; Radix scrolls its chosen option into view.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(async () => {
  cleanup();
  // Native unlisten calls must finish before their IPC mock is cleared.
  await new Promise((resolve) => setTimeout(resolve, 0));
  clearMocks();
});

/**
 * A declared route, as the two settings tables hold it. Each upsert writes
 * its row here unless the test refuses it, so a re-read sees what landed.
 */
function declaredRoute(refuse: { provider?: string; model?: string }): {
  answers: Record<string, Answer>;
  provider: () => Record<string, unknown>;
} {
  let provider = {
    provider_id: "openrouter",
    setting: {
      base_url: "https://openrouter.ai/api/v1",
      auth_mode: "api_key",
      key_env_var: "OPENROUTER_API_KEY",
      timeout_ms: 30000,
      connect_timeout_ms: 5000,
    },
    updated_at: 0,
  };
  let model = {
    algo_id: "embed_content",
    setting: {
      model: "openrouter/openai/text-embedding-3-small",
      embedding_dim: 1536,
      max_input_tokens: 8191,
      tokenizer: "cl100k_base",
      fallback_policy: "reject",
    },
    updated_at: 0,
  };
  return {
    answers: {
      hylla_model_settings_list: () => [model],
      hylla_provider_settings_list: () => [provider],
      hylla_provider_settings_upsert: ({ setting }) => {
        if (refuse.provider) throw refuse.provider;
        provider = setting as typeof provider;
        return null;
      },
      hylla_model_settings_upsert: ({ setting }) => {
        if (refuse.model) throw refuse.model;
        model = setting as typeof model;
        return null;
      },
    },
    provider: () => provider.setting,
  };
}

async function saveNewEndpoint(refuse: { provider?: string; model?: string }) {
  const route = declaredRoute(refuse);
  const native = settingsHost(route.answers);
  await act(async () => {
    render(<EmbeddingRoutePanel />);
  });
  fireEvent.click(screen.getByRole("button", { name: "Edit route" }));
  fireEvent.change(screen.getByLabelText("Endpoint"), {
    target: { value: "https://example.test/v1" },
  });
  await act(async () => {
    fireEvent.click(screen.getByTestId("embed-route-save"));
  });
  return { native, route };
}

it("says the endpoint was saved and the model was not, and re-reads both rows", async () => {
  const { native, route } = await saveNewEndpoint({ model: "disk full" });

  const alert = screen.getByTestId("embed-route-error");
  expect(alert.textContent).toContain(
    "The endpoint for openrouter was saved. The model was not",
  );
  expect(alert.textContent).toContain("disk full");
  // The draft stays open over what was typed, so saving again finishes it.
  expect(screen.getByTestId("embed-route-form")).toBeTruthy();
  expect((screen.getByLabelText("Endpoint") as HTMLInputElement).value).toBe(
    "https://example.test/v1",
  );
  expect(route.provider().base_url).toBe("https://example.test/v1");
  // Opened, re-read at the write, and re-read after the half that landed.
  expect(native.desktop.calls("hylla_model_settings_list")).toHaveLength(3);
  expect(native.desktop.calls("hylla_provider_settings_list")).toHaveLength(3);
  expect(native.desktop.refused()).toEqual([]);
});

it("finishes the route when saved again after the model half failed", async () => {
  const { native } = await saveNewEndpoint({ model: "disk full" });
  native.desktop.answer("hylla_model_settings_upsert", () => null);

  await act(async () => {
    fireEvent.click(screen.getByTestId("embed-route-save"));
  });

  // The endpoint this window wrote is not "saved somewhere else".
  expect(screen.queryByTestId("embed-route-error")).toBeNull();
  expect(screen.queryByTestId("embed-route-form")).toBeNull();
  expect(native.desktop.calls("hylla_model_settings_upsert")).toHaveLength(2);
});

it("says only the refusal when the endpoint half fails, and writes no model", async () => {
  const { native } = await saveNewEndpoint({ provider: "endpoint refused" });

  const alert = screen.getByTestId("embed-route-error");
  expect(alert.textContent).toContain("endpoint refused");
  expect(alert.textContent).not.toContain("was saved");
  expect(screen.getByTestId("embed-route-form")).toBeTruthy();
  expect(native.desktop.calls("hylla_model_settings_upsert")).toEqual([]);
  expect(native.desktop.calls("hylla_model_settings_list")).toHaveLength(2);
});
