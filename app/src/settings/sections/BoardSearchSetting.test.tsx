// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { BoardSearchSettings, ModelSettingWire } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { BoardSearchSetting } from "./BoardSearchSetting";

// The row and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock. Installed before any module loads: some ask
// the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  // jsdom lays out nothing; the select scrolls its chosen option into view.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  clearMocks();
});

const OFF: BoardSearchSettings = {
  embeddings: false,
  keyword_weight: 1,
  vector_weight: 1,
};

const model = (algo_id: string, embedding_dim?: number): ModelSettingWire => ({
  algo_id,
  setting: {
    model: `openrouter/${algo_id}`,
    ...(embedding_dim === undefined ? {} : { embedding_dim }),
  },
  updated_at: 1,
});

/**
 * The desktop holding `start` as its `board.search` row. Its set command
 * stores what it is sent, or throws `refuse`'s words for it as a Tauri
 * command's error crosses the IPC boundary, storing nothing.
 */
function desk(
  start: BoardSearchSettings | null,
  refuse: (s: BoardSearchSettings) => string | null = () => null,
) {
  const stored = { current: start };
  const d = desktop({
    hylla_board_search_settings_get: () => stored.current,
    hylla_board_search_settings_set: ({ settings }) => {
      const s = settings as BoardSearchSettings;
      const no = refuse(s);
      if (no !== null) throw no;
      stored.current = s;
      return s;
    },
    hylla_model_settings_list: () => [
      model("summary"),
      model("embed_board", 1536),
    ],
  });
  return {
    client: d.client,
    stored,
    sent: () => d.calls("hylla_board_search_settings_set"),
  };
}

async function mount(d: ReturnType<typeof desk>) {
  await act(async () => {
    render(<BoardSearchSetting client={d.client} />);
  });
}

const meaning = () => screen.getByRole("switch", { name: "Search by meaning" });
const closeness = () =>
  screen.getByRole("textbox", { name: "Closeness needed" }) as HTMLInputElement;

function openModels() {
  fireEvent.keyDown(screen.getByRole("combobox", { name: "Meaning model" }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("search by meaning, in Settings", () => {
  it("offers only models that read meaning, and turns on once one is picked with a closeness", async () => {
    const d = desk(OFF);
    await mount(d);
    await waitFor(() => expect(meaning().hasAttribute("disabled")).toBe(false));
    expect(meaning().getAttribute("aria-checked")).toBe("false");
    expect(closeness().value).toBe("");

    const options = openModels();
    expect(options.map((o) => o.textContent)).toEqual(["embed_board"]);
    await act(async () => {
      fireEvent.click(options[0]);
    });
    await waitFor(() =>
      expect(d.stored.current).toEqual({
        ...OFF,
        embedding_model: "embed_board",
      }),
    );

    // Kept on Enter, as on leaving the box.
    act(() => closeness().focus());
    fireEvent.change(closeness(), { target: { value: " 0.42 " } });
    await act(async () => {
      fireEvent.keyDown(closeness(), { key: "Enter" });
    });
    await waitFor(() =>
      expect(d.stored.current?.similarity_threshold).toBe(0.42),
    );

    await act(async () => {
      fireEvent.click(meaning());
    });
    await waitFor(() =>
      expect(meaning().getAttribute("aria-checked")).toBe("true"),
    );
    expect(d.stored.current).toEqual({
      embeddings: true,
      embedding_model: "embed_board",
      similarity_threshold: 0.42,
      keyword_weight: 1,
      vector_weight: 1,
    });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says a refusal as the desktop said it, and shows what is still stored", async () => {
    const d = desk(OFF, (s) =>
      s.embeddings
        ? "invalid board search setting `embedding_model`: embeddings are on but no embedding_model names the model to use"
        : null,
    );
    await mount(d);
    await waitFor(() => expect(meaning().hasAttribute("disabled")).toBe(false));
    await act(async () => {
      fireEvent.click(meaning());
    });
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe(
      "Not saved. Invalid board search setting `embedding_model`: embeddings are on but no embedding_model names the model to use",
    );
    expect(meaning().getAttribute("aria-checked")).toBe("false");
    expect(meaning().getAttribute("aria-describedby")).toBe(alert.id);
    // The refusal was not about the closeness, so its box is not marked.
    expect(closeness().getAttribute("aria-invalid")).toBeNull();
    expect(d.stored.current).toEqual(OFF);
    expect(d.sent()).toHaveLength(1);
  });

  it("refuses words that are not a number before asking the desktop", async () => {
    const d = desk({ ...OFF, embedding_model: "embed_board" });
    await mount(d);
    await waitFor(() => expect(meaning().hasAttribute("disabled")).toBe(false));
    fireEvent.change(closeness(), { target: { value: "near" } });
    await act(async () => {
      fireEvent.blur(closeness());
    });
    expect(screen.getByRole("alert").textContent).toBe(
      'Not saved. Not a number: "near". Write one from -1 to 1.',
    );
    expect(closeness().getAttribute("aria-invalid")).toBe("true");
    expect(d.sent()).toHaveLength(0);

    // Put back as it was: nothing is wrong any more, and nothing is sent.
    fireEvent.change(closeness(), { target: { value: "" } });
    await act(async () => {
      fireEvent.blur(closeness());
    });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(closeness().getAttribute("aria-invalid")).toBeNull();
    expect(d.sent()).toHaveLength(0);
  });

  it("says so, and offers nothing to change, when no board search is set up", async () => {
    await mount(desk(null));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(
      "Board search is not set up, so the board finds cards by their words alone. Restart Hylla to set it up.",
    );
    expect(meaning().hasAttribute("disabled")).toBe(true);
    expect(closeness().disabled).toBe(true);
  });
});
