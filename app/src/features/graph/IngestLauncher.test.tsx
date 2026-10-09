// @vitest-environment jsdom

import { foldOpen } from "@/components/ui/fold-bar.test-support";
import {
  type Answer,
  desktop,
  type TestDesktop,
} from "@/features/kanban/desktop.test-support";
import type { HyllaClient, IngestChoices } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { IngestLauncher } from "./GraphPage";
import {
  MAX_WAIT_MS,
  raiseWaitCommand,
  splitRefusal,
  spokenDuration,
} from "./IngestLauncher";

afterEach(() => {
  cleanup();
  clearMocks();
});

const INSTALL_HINT = "rustup component add rust-analyzer";

// `LanguageServerMissing`'s Display, as the desktop IPC delivers it.
const REFUSAL = `ingest refused: \`rust\` code needs a language server and none can run; \`rust-analyzer\` (No such file or directory (os error 2)): install it with \`${INSTALL_HINT}\`. Then run the ingest again.`;

// `Unparseable`'s Display, as the devserver's 400 body carries it.
const UNPARSEABLE =
  "Hylla cannot parse 1 file. Nothing was ingested.\n- .jl: 1 file, e.g. solver.jl. Not supported. Open an issue, or add `*.jl` to this call's ignore list.";

const CHOICES: IngestChoices = {
  artifact_types: [
    {
      name: "code",
      description: "A code repository.",
      covers: ["rust"],
      default_prompt_set: "rust-project",
    },
    {
      name: "ebook",
      description: "Books.",
      covers: ["epub"],
      default_prompt_set: null,
    },
  ],
  prompt_sets: [
    { name: "books", description: null, serves: ["ebook"] },
    { name: "default", description: null, serves: ["code", "ebook"] },
    { name: "rust-project", description: null, serves: ["code"] },
  ],
  wait_timeout_ms: 1_800_000,
};

/** The test sends no ingest; one sent is a fault in the page. */
const NO_INGEST: Answer = () => {
  throw "the test sends no ingest";
};

/**
 * Hylla's own client on a desktop offering `choices`, where `hylla_ingest_start`
 * answers with `ingest`. The desktop has no trust commands: an ingest that
 * asked for one would be refused.
 */
function desktopWith(
  ingest: Answer = NO_INGEST,
  choices: IngestChoices = CHOICES,
): TestDesktop & { sent: () => unknown[] } {
  const d = desktop({
    hylla_ingest_choices: () => choices,
    hylla_ingest_type_default_set: () => null,
    hylla_ingest_start: ingest,
  });
  return {
    ...d,
    sent: () => d.calls("hylla_ingest_start").map((c) => c.request),
  };
}

/** The desktop refusing the ingest with `body`, as `FeError` crosses IPC. */
function refusing(body: unknown): Answer {
  return () => {
    throw body;
  };
}

async function renderLauncher(client: HyllaClient) {
  await act(async () => {
    render(<IngestLauncher client={client} />);
  });
}

async function ingest(path: string) {
  fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
    target: { value: path },
  });
  await act(async () => {
    fireEvent.click(screen.getByTestId("ingest-submit"));
  });
}

function select(testId: string): HTMLSelectElement {
  return screen.getByTestId(testId) as HTMLSelectElement;
}

async function choose(testId: string, value: string) {
  await act(async () => {
    fireEvent.change(select(testId), { target: { value } });
  });
}

describe("IngestLauncher", () => {
  it("says not to ingest untrusted code, with the reason one click away", async () => {
    const { client } = desktopWith();
    await renderLauncher(client);
    const warning = screen.getByTestId("ingest-untrusted-warning");
    expect(warning.querySelector("[data-fold-bar]")?.textContent).toBe(
      "Do not ingest untrusted code.",
    );
    const reason = within(warning).getByText(/run code from the repo/);
    expect(foldOpen(reason)).toBe(false);
    expect(reason.closest("[hidden]")).not.toBeNull();
    fireEvent.click(within(warning).getByText("Do not ingest untrusted code."));
    expect(foldOpen(reason)).toBe(true);
    expect(reason.closest("[hidden]")).toBeNull();
  });

  it("ingests with no trust check and no trust dialog", async () => {
    const d = desktopWith(() => ({
      nodes_written: 3,
      not_read: { groups: [] },
    }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    await ingest("/work/never-trusted");
    expect(d.sent()).toHaveLength(1);
    expect(d.calls("hylla_trust_check")).toEqual([]);
    expect(d.calls("hylla_trust_set")).toEqual([]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByTestId("ingest-status").textContent).toContain(
      "Ingested 3 nodes from /work/never-trusted.",
    );
  });

  it("starts with nothing chosen and cannot ingest until both are", async () => {
    const { client } = desktopWith();
    await renderLauncher(client);

    expect(select("ingest-type").value).toBe("");
    expect(select("ingest-type").selectedOptions[0].textContent).toBe(
      "Choose a type",
    );
    expect(select("ingest-prompt-set").value).toBe("");
    expect(select("ingest-type").required).toBe(true);
    expect(select("ingest-prompt-set").required).toBe(true);
    fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
      target: { value: "/work/rust-fixture" },
    });
    expect(
      (screen.getByTestId("ingest-submit") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("fills the prompt set only from the user's saved choice for the type", async () => {
    const d = desktopWith(() => ({ nodes_written: 3 }));
    await renderLauncher(d.client);

    await choose("ingest-type", "code");
    expect(select("ingest-prompt-set").value).toBe("rust-project");
    expect(screen.getByLabelText("Prompt set")).toBe(
      select("ingest-prompt-set"),
    );

    await ingest("/work/rust-fixture");
    expect(d.sent()).toEqual([
      expect.objectContaining({
        artifact_type: "code",
        prompt_profile: "rust-project",
        ignore: [],
      }),
    ]);

    // Nothing saved for ebook: the field stays empty rather than picking one.
    await choose("ingest-type", "ebook");
    expect(select("ingest-prompt-set").value).toBe("");
    expect(select("ingest-prompt-set").selectedOptions[0].textContent).toBe(
      "Choose one",
    );
  });

  it("filters prompt sets by the chosen type", async () => {
    const { client } = desktopWith();
    await renderLauncher(client);
    const sets = () =>
      Array.from(select("ingest-prompt-set").options)
        .filter((o) => !o.disabled)
        .map((o) => o.value);
    expect(sets()).toEqual([]);

    await choose("ingest-type", "code");
    expect(sets()).toEqual(["default", "rust-project"]);
    await choose("ingest-type", "ebook");
    expect(sets()).toEqual(["books", "default"]);
  });

  it("saves a new choice for the type only when asked", async () => {
    const d = desktopWith();
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    expect(d.calls("hylla_ingest_type_default_set")).toEqual([]);
    await act(async () => {
      fireEvent.change(select("ingest-prompt-set"), {
        target: { value: "default" },
      });
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId("ingest-save-default"));
    });
    expect(d.calls("hylla_ingest_type_default_set")).toEqual([
      { request: { artifact_type: "code", prompt_set: "default" } },
    ]);
  });

  it("sends the ignore list one pattern per line", async () => {
    const d = desktopWith(() => ({ nodes_written: 1 }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    const hint = screen.getByLabelText("Patterns to leave out");
    expect(hint.getAttribute("placeholder")).toBeNull();
    expect(
      document.getElementById(hint.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toContain("One pattern per line");
    fireEvent.change(hint, {
      target: { value: "*.jl\n\n  LICENSE  \n" },
    });
    await ingest("/work/julia");
    expect(d.sent()).toEqual([
      expect.objectContaining({ ignore: ["*.jl", "LICENSE"] }),
    ]);
  });

  it("names every file the walk left out after an ingest lands", async () => {
    const ingestStart = vi.fn(async () => ({
      nodes_written: 1,
      not_read: {
        groups: [
          { reason: "never_ingested", group: ".env", files: [".env"] },
          {
            reason: "skip_list",
            group: "vendor/",
            files: ["vendor/a.jl", "vendor/b.jl"],
          },
          {
            reason: "build_surface",
            group: "Dockerfile",
            files: ["Dockerfile"],
          },
          {
            reason: "dependency_data",
            group: "Cargo.lock",
            files: ["Cargo.lock"],
          },
        ],
      },
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/julia");

    const notRead = await screen.findByTestId("ingest-not-read");
    expect(within(notRead).getByText("Not read: 3 files")).toBeTruthy();
    expect(notRead.textContent).toContain(
      "Never ingested (may hold secrets): .env",
    );
    expect(notRead.textContent).toContain("On the skip list: vendor/ (2)");
    expect(notRead.textContent).not.toContain("Cargo.lock");
    expect(notRead.textContent).not.toContain("Dockerfile");

    const read = screen.getByTestId("ingest-read-another-way");
    expect(within(read).getByText("Read another way: 2 files")).toBeTruthy();
    expect(read.textContent).toContain("As a build surface: Dockerfile");
    expect(read.textContent).toContain("As dependency data: Cargo.lock");
  });

  it("names each server queried without a ready signal, and what that means", async () => {
    const ingestStart = vi.fn(async () => ({
      nodes_written: 4,
      not_read: { groups: [] },
      servers_without_ready_signal: [
        { language: "python", command: "pyright-langserver" },
        { language: "typescript", command: "tsc" },
      ],
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/mixed");

    const warning = await screen.findByTestId("ingest-no-ready-signal");
    expect(warning.getAttribute("role")).toBe("alert");
    expect(warning.getAttribute("data-tone")).toBe("warning");
    expect(within(warning).getByText("Edges may be missing")).toBeTruthy();
    expect(
      within(warning)
        .getAllByRole("listitem")
        .slice(0, 2)
        .map((li) => li.textContent),
    ).toEqual(["python (pyright-langserver)", "typescript (tsc)"]);
    expect(foldOpen(within(warning).getByText("What this means"))).toBe(false);
    expect(warning.textContent).toContain(
      "hylla lsp add <language> --ready-signal",
    );
    expect(screen.getByTestId("ingest-status").textContent).toContain(
      "Ingested 4 nodes",
    );
  });

  it("shows no ready-signal warning when every server declared one", async () => {
    const ingestStart = vi.fn(async () => ({
      nodes_written: 4,
      not_read: { groups: [] },
      servers_without_ready_signal: [],
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/rust");
    await screen.findByTestId("ingest-status");
    expect(screen.queryByTestId("ingest-no-ready-signal")).toBeNull();
  });

  it("shows no not-read heading when every left-out file is read another way", async () => {
    const ingestStart = vi.fn(async () => ({
      nodes_written: 1,
      not_read: {
        groups: [
          {
            reason: "dependency_data",
            group: "Cargo.lock",
            files: ["Cargo.lock"],
          },
        ],
      },
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/rust");

    await screen.findByTestId("ingest-read-another-way");
    expect(screen.queryByTestId("ingest-not-read")).toBeNull();
  });

  it("opens the ignore box when the type does not cover a file", async () => {
    const { client } = desktopWith(
      refusing({
        error: "The type `code` does not cover 1 file.",
        type_does_not_cover: { artifact_type: "code" },
      }),
    );
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/mixed");
    await screen.findByRole("alert");
    expect(foldOpen(screen.getByLabelText("Patterns to leave out"))).toBe(true);
  });

  it("opens the ignore box from the typed refusal, never from its words", async () => {
    const { client } = desktopWith(refusing(UNPARSEABLE));
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/julia");
    await screen.findByRole("alert");
    expect(foldOpen(screen.getByLabelText("Patterns to leave out"))).toBe(
      false,
    );
  });

  it("renders the refusal as an alert with a short first line", async () => {
    const { client } = desktopWith(
      refusing({ error: UNPARSEABLE, unparseable: { formats: [] } }),
    );
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/julia");

    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(within(alert).getByTestId("ingest-error-headline").textContent).toBe(
      "Hylla cannot parse 1 file. Nothing was ingested.",
    );
    expect(alert.textContent).toContain("solver.jl");
    expect(alert.textContent).not.toContain("{");
    expect(foldOpen(screen.getByLabelText("Patterns to leave out"))).toBe(true);
  });

  it("waits the declared time and counts up while the ingest runs", async () => {
    vi.useFakeTimers();
    try {
      let land: (v: unknown) => void = () => {};
      const ingestStart = vi.fn(
        () =>
          new Promise((resolve) => {
            land = resolve;
          }),
      );
      const d = desktopWith(ingestStart);
      await renderLauncher(d.client);
      await choose("ingest-type", "code");
      await ingest("/work/slow");

      expect(d.sent()).toEqual([
        expect.objectContaining({ repo: "/work/slow" }),
      ]);
      const progress = screen.getByTestId("ingest-progress");
      expect(within(progress).getByRole("status").textContent).toBe(
        "Ingesting…",
      );
      expect(progress.textContent).toContain("Waits up to 30 min.");
      expect(screen.getByTestId("ingest-elapsed").textContent).toBe(
        "0 s so far",
      );

      await act(async () => {
        await vi.advanceTimersByTimeAsync(12_000);
      });
      expect(screen.getByTestId("ingest-elapsed").textContent).toBe(
        "12 s so far",
      );
      expect(screen.queryByRole("alert")).toBeNull();

      await act(async () => {
        land({ nodes_written: 5, not_read: { groups: [] } });
      });
      expect(screen.queryByTestId("ingest-progress")).toBeNull();
      expect(screen.getByTestId("ingest-status").textContent).toContain(
        "Ingested 5 nodes from /work/slow.",
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("a wait that runs out says the ingest may still be running, not that it was blocked", async () => {
    // The declared wait is the client's own deadline on a desktop that never
    // answers.
    const { client } = desktopWith(() => new Promise(() => {}), {
      ...CHOICES,
      wait_timeout_ms: 2_000,
    });
    await renderLauncher(client);
    await choose("ingest-type", "code");
    vi.useFakeTimers();
    try {
      await ingest("/work/slow");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2_000);
      });
    } finally {
      vi.useRealTimers();
    }

    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-testid")).toBe("ingest-timeout");
    expect(alert.getAttribute("data-tone")).toBe("warning");
    expect(alert.textContent).toContain("Stopped waiting");
    expect(
      within(alert).getByTestId("ingest-timeout-headline").textContent,
    ).toBe("No answer after 2 s.");
    expect(alert.textContent).toContain("The ingest may still be running.");
    expect(alert.textContent).not.toContain("Ingest blocked");
    expect(alert.textContent).not.toContain("timed out after");
    const how = within(alert)
      .getByText("How to wait longer")
      .closest("[data-fold]") as HTMLElement;
    expect(foldOpen(how)).toBe(false);
    expect(how.textContent).toContain(
      `hylla settings set ingest.wait '{"timeout_ms": 4000}'`,
    );
    expect(screen.queryByTestId("ingest-progress")).toBeNull();
  });

  it("shows a missing language server as an alert naming the language and install hint", async () => {
    const { client } = desktopWith(refusing(REFUSAL));
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/rust-fixture");

    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("rust code needs a language server");
    expect(alert.textContent).toContain(INSTALL_HINT);
    expect(within(alert).getByText(INSTALL_HINT).tagName).toBe("CODE");
  });
});

describe("spokenDuration", () => {
  it("says whole units, largest first", () => {
    expect(spokenDuration(0)).toBe("0 s");
    expect(spokenDuration(2_000)).toBe("2 s");
    expect(spokenDuration(65_000)).toBe("1 min 5 s");
    expect(spokenDuration(1_800_000)).toBe("30 min");
    expect(spokenDuration(5_400_000)).toBe("1 h 30 min");
    expect(spokenDuration(3_600_000)).toBe("1 h");
  });
});

describe("raiseWaitCommand", () => {
  it("doubles, caps at the timer ceiling, and offers nothing at it", () => {
    expect(raiseWaitCommand(2_000)).toBe(
      `hylla settings set ingest.wait '{"timeout_ms": 4000}'`,
    );
    expect(raiseWaitCommand(MAX_WAIT_MS - 1)).toBe(
      `hylla settings set ingest.wait '{"timeout_ms": ${MAX_WAIT_MS}}'`,
    );
    expect(raiseWaitCommand(MAX_WAIT_MS)).toBeNull();
    expect(MAX_WAIT_MS).toBe(2_147_483_647);
  });
});

describe("splitRefusal", () => {
  it("keeps the first line apart and folds nothing away", () => {
    expect(splitRefusal("one\n- two\n- three")).toEqual({
      headline: "one",
      sections: [{ heading: null, items: ["two", "three"] }],
      lineCount: 2,
    });
    expect(splitRefusal('400 /ingest: {"error":"bad"}')).toEqual({
      headline: "bad",
      sections: [],
      lineCount: 0,
    });
  });

  it("makes a line without a bullet the heading of the items after it", () => {
    expect(
      splitRefusal(
        "Cannot parse.\n- .jl: 1 file\nNot read: 2 files.\n- On the skip list: 1 file\n- Dot paths: 1 file\nRead another way: 1 file.\n- As dependency data: 1 file",
      ).sections,
    ).toEqual([
      { heading: null, items: [".jl: 1 file"] },
      {
        heading: "Not read: 2 files.",
        items: ["On the skip list: 1 file", "Dot paths: 1 file"],
      },
      {
        heading: "Read another way: 1 file.",
        items: ["As dependency data: 1 file"],
      },
    ]);
  });
});

describe("refusal headings", () => {
  it("renders each section heading outside the bullet list", async () => {
    const message =
      "Hylla cannot parse 1 file. Nothing was ingested.\n- .jl: 1 file\nNot read: 1 file.\n- Dot paths: 1 file: `.config/tool.jl`.\nRead another way: 1 file.\n- As dependency data: 1 file: `Cargo.lock`.";
    const { client } = desktopWith(refusing(message));
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/julia");
    const alert = await screen.findByRole("alert");
    const headings = within(alert).getAllByTestId("ingest-error-heading");
    expect(headings.map((h) => h.textContent)).toEqual([
      "Not read: 1 file.",
      "Read another way: 1 file.",
    ]);
    for (const h of headings) expect(h.closest("li")).toBeNull();
    const items = [...alert.querySelectorAll("li")].map((li) => li.textContent);
    expect(items).not.toContain("Not read: 1 file.");
    expect(items).toContain("As dependency data: 1 file: Cargo.lock.");
  });

  it("renders a line that heads no items as a plain line", async () => {
    const message =
      "Hylla cannot parse 1 file. Nothing was ingested.\n- .jl: 1 file\nOr split them as plain text: declare `plain_text` on this call.\nNot read: 1 file.\n- Dot paths: 1 file: `.config/tool.jl`.";
    const { client } = desktopWith(refusing(message));
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/julia");
    const alert = await screen.findByRole("alert");
    expect(
      within(alert)
        .getAllByTestId("ingest-error-heading")
        .map((h) => h.textContent),
    ).toEqual(["Not read: 1 file."]);
    const lines = within(alert).getAllByTestId("ingest-error-line");
    expect(lines.map((l) => l.textContent)).toEqual([
      "Or split them as plain text: declare plain_text on this call.",
    ]);
    expect(lines[0].className).not.toContain("font-semibold");
  });
});
