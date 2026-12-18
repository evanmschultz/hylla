// @vitest-environment jsdom

import { foldOpen } from "@/components/ui/fold-bar.test-support";
import {
  type Answer,
  desktop,
  type TestDesktop,
} from "@/features/kanban/desktop.test-support";
import {
  createHyllaClient,
  type HyllaClient,
  type IngestChoices,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GraphShell } from "./GraphBar";
import { IngestLauncher } from "./GraphPage";
import { graphLayoutFor, useGraphBar } from "./graphLayout";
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

  it("names no artifact or branch, so the core decides both", async () => {
    const d = desktopWith(() => ({ nodes_written: 1 }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    await ingest("/work/lanes/wt-feature");
    expect(d.sent()).toHaveLength(1);
    expect(d.sent()[0]).not.toHaveProperty("artifact");
  });

  it("sends the name given as the artifact id, for a folder with no git origin", async () => {
    const d = desktopWith(() => ({ nodes_written: 1 }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
      target: { value: "/work/notes" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
      target: { value: "  my-notes  " },
    });
    await ingest("/work/notes");
    expect(d.sent()).toHaveLength(1);
    expect(d.sent()[0]).toHaveProperty("artifact", { artifact_id: "my-notes" });
  });

  it("clears the name when the path changes, so it never names another folder", async () => {
    const d = desktopWith(() => ({ nodes_written: 1 }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    const nameBox = () =>
      screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement;
    fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
      target: { value: "/work/notes" },
    });
    fireEvent.change(nameBox(), { target: { value: "my-notes" } });
    await ingest("/work/other");
    expect(nameBox().value).toBe("");
    expect(d.sent()).toHaveLength(1);
    expect(d.sent()[0]).not.toHaveProperty("artifact");
  });

  it("reuses the successful name for the same path but not another folder", async () => {
    const d = desktopWith(() => ({ nodes_written: 1 }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
      target: { value: "/work/notes" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
      target: { value: "my-notes" },
    });
    await ingest("/work/notes");
    expect(d.sent()[0]).toHaveProperty("artifact", { artifact_id: "my-notes" });
    expect(
      (screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value,
    ).toBe("my-notes");
    await ingest("/work/notes");
    expect(d.sent()[1]).toHaveProperty("artifact", { artifact_id: "my-notes" });
    await ingest("/work/other");
    expect(d.sent()).toHaveLength(3);
    expect(d.sent()[2]).not.toHaveProperty("artifact");
  });

  it("shows the artifact and branch the core stored the ingest under", async () => {
    const d = desktopWith(() => ({
      nodes_written: 2,
      not_read: { groups: [] },
      artifact: { artifact_id: "github.com/a/b", branch: "feature-x" },
    }));
    await renderLauncher(d.client);
    await choose("ingest-type", "code");
    await ingest("/work/lanes/wt-feature");
    expect(screen.getByTestId("ingest-stored").textContent).toBe(
      "Stored as github.com/a/b, branch feature-x.",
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
            group: ".github/workflows/ci.yml",
            files: [".github/workflows/ci.yml"],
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
    expect(notRead.textContent).not.toContain(".github/workflows/ci.yml");

    const read = screen.getByTestId("ingest-read-another-way");
    expect(within(read).getByText("Read another way: 2 files")).toBeTruthy();
    expect(read.textContent).toContain(
      "As a build surface: .github/workflows/ci.yml",
    );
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

  it("names a key, a file that is not text and one over the size limit, each by its reason", async () => {
    const ingestStart = vi.fn(async () => ({
      nodes_written: 1,
      not_read: {
        groups: [
          {
            reason: "key_or_certificate",
            group: "server.pem",
            files: ["server.pem"],
          },
          { reason: "not_text", group: "blob.bin", files: ["blob.bin"] },
          {
            reason: "over_size_limit",
            group: "huge.log",
            files: ["huge.log"],
          },
        ],
      },
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/keys");

    const notRead = await screen.findByTestId("ingest-not-read");
    expect(within(notRead).getByText("Not read: 3 files")).toBeTruthy();
    expect(notRead.textContent).toContain(
      "Private key or certificate, never read: server.pem",
    );
    expect(notRead.textContent).toContain("Not text: blob.bin");
    expect(notRead.textContent).toContain(
      "Over the plain-text size limit: huge.log",
    );
    expect(notRead.textContent).not.toContain("undefined");
  });

  it("warns loudly and names every file split as plain text", async () => {
    const warning =
      "WEAKER RESULT: 2 files were split as plain text, because Hylla has no parser for them.";
    const ingestStart = vi.fn(async () => ({
      nodes_written: 3,
      not_read: { groups: [] },
      plain_text: {
        warning,
        label: "plain-text",
        splitter_version: 1,
        size_chars: 40,
        files: ["LICENSE", "notes.txt"],
      },
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/notes");

    const plain = await screen.findByTestId("ingest-plain-text");
    expect(plain.getAttribute("role")).toBe("alert");
    expect(plain.getAttribute("data-tone")).toBe("warning");
    expect(within(plain).getByText(warning)).toBeTruthy();
    const fold = within(plain).getByText(
      "Split as plain text, no parser: 2 files",
    );
    expect(foldOpen(fold)).toBe(false);
    expect(
      within(screen.getByTestId("ingest-plain-text-files"))
        .getAllByRole("listitem", { hidden: true })
        .map((li) => li.textContent),
    ).toEqual(["LICENSE", "notes.txt"]);
  });

  it("shows no plain-text warning when no file was split", async () => {
    const ingestStart = vi.fn(async () => ({
      nodes_written: 1,
      not_read: { groups: [] },
      plain_text: null,
    }));
    const { client } = desktopWith(ingestStart);
    await renderLauncher(client);
    await choose("ingest-type", "code");
    await ingest("/work/rust");
    await screen.findByTestId("ingest-status");
    expect(screen.queryByTestId("ingest-plain-text")).toBeNull();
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

// Hold HTTP headers, not Hylla methods: the real client decodes each Response.
function choicesServer() {
  const baseUrl = "http://ingest-choices.test";
  const requests: {
    resolve: (response: Response) => void;
    reject: (error: Error) => void;
  }[] = [];
  const pending = new Set<(response: Response) => void>();
  const saves: unknown[] = [];
  const unexpected: string[] = [];
  const fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input));
    if (url.origin === baseUrl && url.search === "") {
      if (url.pathname === "/ingest_choices" && init?.method === "GET") {
        return new Promise<Response>((resolve, reject) => {
          const finish = (response: Response) => {
            pending.delete(finish);
            resolve(response);
          };
          pending.add(finish);
          requests.push({
            resolve: finish,
            reject: (error) => {
              pending.delete(finish);
              reject(error);
            },
          });
        });
      }
      if (url.pathname === "/ingest_type_default" && init?.method === "POST") {
        saves.push(JSON.parse(String(init.body)));
        return new Response(null, { status: 204 });
      }
    }
    const message = `Unexpected request: ${init?.method} ${url}`;
    unexpected.push(message);
    throw new Error(message);
  });
  const response = (choices: IngestChoices) =>
    new Response(JSON.stringify(choices), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  return {
    client: createHyllaClient({ transport: { kind: "http", baseUrl } }),
    fetch,
    requests,
    saves,
    unexpected,
    answer(index: number, choices = CHOICES) {
      requests[index].resolve(response(choices));
    },
    drain() {
      for (const resolve of pending) resolve(response(CHOICES));
    },
  };
}

async function flushChoices(action: () => void = () => {}) {
  await act(async () => {
    action();
    await vi.advanceTimersByTimeAsync(0);
  });
}

function expectLiveChoice() {
  expect(select("ingest-type").value).toBe("code");
  expect(select("ingest-prompt-set").value).toBe("default");
  expect(select("ingest-prompt-set").disabled).toBe(false);
  expect(screen.getByTestId("ingest-save-default").textContent).toBe(
    "Remember “default” for code",
  );
  expect(screen.queryByRole("alert")).toBeNull();
}

// This payload would replace both menus if even setChoices escaped the guard.
const STALE_CHOICES: IngestChoices = {
  artifact_types: [
    {
      name: "stale",
      description: "A stale type.",
      covers: ["text"],
      default_prompt_set: "stale-prompt",
    },
  ],
  prompt_sets: [{ name: "stale-prompt", description: null, serves: ["stale"] }],
  wait_timeout_ms: 1_000,
};

describe("IngestLauncher choices lifecycle over HTTP", () => {
  let server: ReturnType<typeof choicesServer>;

  beforeEach(() => {
    vi.useFakeTimers();
    server = choicesServer();
    vi.stubGlobal("fetch", server.fetch);
  });

  afterEach(async () => {
    try {
      cleanup();
      await flushChoices(() => server.drain());
      expect(server.unexpected).toEqual([]);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  async function mountStrictAndChoose() {
    await flushChoices(() => {
      render(
        <StrictMode>
          <IngestLauncher client={server.client} />
        </StrictMode>,
      );
    });
    expect(server.requests).toHaveLength(2);
    await flushChoices(() => server.answer(1));
    await choose("ingest-type", "code");
    await choose("ingest-prompt-set", "default");
    expectLiveChoice();
  }

  it("ignores an obsolete mount success after the live selection", async () => {
    await mountStrictAndChoose();
    await flushChoices(() => server.answer(0, STALE_CHOICES));
    expectLiveChoice();
    expect(
      Array.from(select("ingest-type").options).map((option) => option.value),
    ).toEqual(["", "code", "ebook"]);
    expect(
      Array.from(select("ingest-prompt-set").options).map(
        (option) => option.value,
      ),
    ).toEqual(["", "default", "rust-project"]);
    expect(server.saves).toEqual([]);
  });

  it("ignores an obsolete mount rejection after the live selection", async () => {
    await mountStrictAndChoose();
    await flushChoices(() => {
      server.requests[0].reject(new TypeError("Stale connection failed"));
    });
    expectLiveChoice();
  });

  it("shows the active mount failure as an error alert", async () => {
    await flushChoices(() => render(<IngestLauncher client={server.client} />));
    expect(server.requests).toHaveLength(1);
    await flushChoices(() => {
      server.requests[0].reject(new TypeError("Active connection failed"));
    });
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("request to /ingest_choices failed");
    expect(select("ingest-type").disabled).toBe(true);
  });

  it("cannot Remember while the sole non-Strict mount response is pending", async () => {
    const view = render(<IngestLauncher client={server.client} />);
    await flushChoices();
    expect(server.requests).toHaveLength(1);
    expect(select("ingest-type").disabled).toBe(true);
    expect(select("ingest-prompt-set").disabled).toBe(true);
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    expect(server.saves).toEqual([]);

    // Ordinary renders must not restart the mount load.
    fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
      target: { value: "/work/choices" },
    });
    view.rerender(<IngestLauncher client={server.client} />);
    await flushChoices();
    expect(server.requests).toHaveLength(1);
    expect(select("ingest-type").disabled).toBe(true);
    expect(select("ingest-prompt-set").disabled).toBe(true);
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    expect(server.saves).toEqual([]);

    await flushChoices(() => server.answer(0));
    expect(select("ingest-type").disabled).toBe(false);
    await choose("ingest-type", "code");
    expect(select("ingest-prompt-set").value).toBe("rust-project");
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    await choose("ingest-prompt-set", "default");
    expectLiveChoice();
    expect(server.requests).toHaveLength(1);
    expect(server.saves).toEqual([]);
  });

  it("Remember refresh keeps the declared type and uses its new saved default", async () => {
    await renderLauncher(server.client);
    await flushChoices(() => server.answer(0));
    await choose("ingest-type", "code");
    await choose("ingest-prompt-set", "default");
    expect(select("ingest-prompt-set").value).toBe("default");
    await flushChoices(() =>
      fireEvent.click(screen.getByTestId("ingest-save-default")),
    );
    expect(server.saves).toEqual([
      { artifact_type: "code", prompt_set: "default" },
    ]);
    expect(server.requests).toHaveLength(2);
    await flushChoices(() =>
      server.answer(1, {
        ...CHOICES,
        artifact_types: CHOICES.artifact_types.map((type) =>
          type.name === "code"
            ? { ...type, default_prompt_set: "rust-project" }
            : type,
        ),
      }),
    );
    expect(select("ingest-type").value).toBe("code");
    expect(select("ingest-prompt-set").value).toBe("rust-project");
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("Remember refresh clears a type removed from the declarations", async () => {
    await renderLauncher(server.client);
    await flushChoices(() => server.answer(0));
    await choose("ingest-type", "code");
    await choose("ingest-prompt-set", "default");
    await flushChoices(() =>
      fireEvent.click(screen.getByTestId("ingest-save-default")),
    );
    expect(server.saves).toEqual([
      { artifact_type: "code", prompt_set: "default" },
    ]);
    expect(server.requests).toHaveLength(2);
    await flushChoices(() => server.answer(1, STALE_CHOICES));
    expect(select("ingest-type").value).toBe("");
    expect(select("ingest-prompt-set").value).toBe("");
    expect(select("ingest-prompt-set").disabled).toBe(true);
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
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
      "Hylla cannot read 1 file as declared. Nothing was ingested.\n- rows.jsonl: 1 file\nFix the file, or add it to this call's ignore list.\nNot read: 1 file.\n- Dot paths: 1 file: `.config/tool.jl`.";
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
      "Fix the file, or add it to this call's ignore list.",
    ]);
    expect(lines[0].className).not.toContain("font-semibold");
  });
});

describe("a running ingest in the bar's bands", () => {
  it("shows on the Ingest button while its box is closed, and goes when it ends", async () => {
    let finish: (value: unknown) => void = () => {};
    const d = desktopWith(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    await act(async () => {
      render(
        <GraphShell layout={graphLayoutFor(375, 667)}>
          <IngestLauncher client={d.client} />
        </GraphShell>,
      );
    });
    await choose("ingest-type", "code");
    await ingest("/work/repo");
    const button = screen.getByTestId("graph-bar-ingest");
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(button.getAttribute("aria-label")).toBe(
      "Ingest a repository: running",
    );
    expect(screen.getByTestId("graph-bar-ingest-running")).toBeTruthy();
    await act(async () => {
      finish({ nodes_written: 1, not_read: { groups: [] } });
    });
    expect(button.getAttribute("aria-label")).toBe("Ingest a repository");
    expect(screen.queryByTestId("graph-bar-ingest-running")).toBeNull();
  });
});

describe("the clock of a running ingest", () => {
  it("stays in the ingest box: the frame's other parts and the button's name keep still", async () => {
    vi.useFakeTimers();
    try {
      let renders = 0;
      /** Reads the bar's state, as the graph's body does. */
      function Reader(): null {
        useGraphBar();
        renders += 1;
        return null;
      }
      const d = desktopWith(() => new Promise(() => {}));
      await act(async () => {
        render(
          <GraphShell layout={graphLayoutFor(375, 667)}>
            <Reader />
            <IngestLauncher client={d.client} />
          </GraphShell>,
        );
      });
      await choose("ingest-type", "code");
      await ingest("/work/slow");
      const button = screen.getByTestId("graph-bar-ingest");
      const name = button.getAttribute("aria-label");
      const before = renders;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(screen.getByTestId("ingest-elapsed").textContent).toBe(
        "5 s so far",
      );
      expect(renders).toBe(before);
      expect(button.getAttribute("aria-label")).toBe(name);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the ingest form in the wide band's column", () => {
  it("stays whole while a press on one of its toggles takes focus from the path", async () => {
    const d = desktopWith();
    await act(async () => {
      render(
        <GraphShell layout={graphLayoutFor(1280, 800)}>
          <IngestLauncher client={d.client} />
        </GraphShell>,
      );
    });
    const more = screen.getByTestId("ingest-more");
    expect(more.className).toBe("hidden");
    const path = screen.getByLabelText("Repository path to ingest");
    fireEvent.focusIn(path);
    expect(more.className).toBe("contents");
    for (const title of ["Leave files out", "Do not ingest untrusted code."]) {
      const toggle = within(more).getByText(title);
      // WebKit focuses no button on a click: the path's blur names nothing.
      fireEvent.pointerDown(toggle);
      fireEvent.focusOut(path, { relatedTarget: null });
      expect(more.className, title).toBe("contents");
      fireEvent.pointerUp(toggle);
      fireEvent.click(toggle);
      expect(more.className, title).toBe("contents");
      fireEvent.focusIn(path);
    }
    // Focus that leaves with no press inside rests the form again.
    fireEvent.focusOut(path, { relatedTarget: null });
    expect(more.className).toBe("hidden");
  });

  it("rests again on a press outside after a press on its text left focus on the page", async () => {
    const d = desktopWith();
    await act(async () => {
      render(
        <>
          <GraphShell layout={graphLayoutFor(1280, 800)}>
            <IngestLauncher client={d.client} />
          </GraphShell>
          <p>outside the graph</p>
        </>,
      );
    });
    const more = screen.getByTestId("ingest-more");
    const path = screen.getByLabelText("Repository path to ingest");
    act(() => path.focus());
    expect(more.className).toBe("contents");
    // A press on the form's own ground, which takes no focus: the browser
    // takes focus off the path and puts it on the page's body, with the
    // press under way.
    fireEvent.pointerDown(more);
    act(() => path.blur());
    expect(document.activeElement).toBe(document.body);
    fireEvent.pointerUp(more);
    // The reader is still in the form.
    expect(more.className).toBe("contents");
    // A press outside is leaving it.
    fireEvent.pointerDown(screen.getByText("outside the graph"));
    expect(more.className).toBe("hidden");
  });
});
