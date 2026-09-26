// @vitest-environment jsdom

import {
  type HyllaClient,
  HyllaClientError,
  type IngestChoices,
} from "@/lib/hylla";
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
import { splitRefusal } from "./IngestLauncher";

afterEach(cleanup);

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
};

function clientWith(ingestStart: HyllaClient["ingestStart"]) {
  const ingestTypeDefaultSet = vi.fn(async () => undefined);
  const client = {
    trustCheck: vi.fn(async () => "trusted" as const),
    ingestChoices: vi.fn(async () => CHOICES),
    ingestTypeDefaultSet,
    ingestStart,
  } as unknown as HyllaClient;
  return { client, ingestTypeDefaultSet };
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

describe("IngestLauncher", () => {
  it("prefills the prompt set from the saved type default, visibly", async () => {
    const ingestStart = vi.fn(async () => ({ nodes_written: 3 }));
    const { client } = clientWith(ingestStart as never);
    await renderLauncher(client);

    expect(select("ingest-type").value).toBe("code");
    expect(select("ingest-prompt-set").value).toBe("rust-project");
    expect(screen.getByLabelText("Prompt set")).toBe(
      select("ingest-prompt-set"),
    );

    await ingest("/work/rust-fixture");
    expect(ingestStart).toHaveBeenCalledWith(
      expect.objectContaining({
        artifact_type: "code",
        prompt_profile: "rust-project",
        ignore: [],
      }),
    );
  });

  it("filters prompt sets by the chosen type", async () => {
    const { client } = clientWith(vi.fn() as never);
    await renderLauncher(client);
    const sets = () =>
      Array.from(select("ingest-prompt-set").options).map((o) => o.value);
    expect(sets()).toEqual(["default", "rust-project"]);

    await act(async () => {
      fireEvent.change(select("ingest-type"), { target: { value: "ebook" } });
    });
    expect(sets()).toEqual(["books", "default"]);
    expect(select("ingest-prompt-set").value).toBe("books");
  });

  it("saves a new choice for the type only when asked", async () => {
    const { client, ingestTypeDefaultSet } = clientWith(vi.fn() as never);
    await renderLauncher(client);
    expect(screen.queryByTestId("ingest-save-default")).toBeNull();
    await act(async () => {
      fireEvent.change(select("ingest-prompt-set"), {
        target: { value: "default" },
      });
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId("ingest-save-default"));
    });
    expect(ingestTypeDefaultSet).toHaveBeenCalledWith({
      artifact_type: "code",
      prompt_set: "default",
    });
  });

  it("sends the ignore list one pattern per line", async () => {
    const ingestStart = vi.fn(async () => ({ nodes_written: 1 }));
    const { client } = clientWith(ingestStart as never);
    await renderLauncher(client);
    fireEvent.change(screen.getByLabelText("Patterns to leave out"), {
      target: { value: "*.jl\n\n  LICENSE  \n" },
    });
    await ingest("/work/julia");
    expect(ingestStart).toHaveBeenCalledWith(
      expect.objectContaining({ ignore: ["*.jl", "LICENSE"] }),
    );
  });

  it("renders the refusal as an alert with a short first line", async () => {
    const { client } = clientWith(
      vi.fn(async () => {
        throw new HyllaClientError(
          "http",
          `400 /ingest: ${JSON.stringify({ error: UNPARSEABLE, unparseable: {} })}`,
        );
      }) as never,
    );
    await renderLauncher(client);
    await ingest("/work/julia");

    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(within(alert).getByTestId("ingest-error-headline").textContent).toBe(
      "Hylla cannot parse 1 file. Nothing was ingested.",
    );
    expect(alert.textContent).toContain("solver.jl");
    expect(alert.textContent).not.toContain("{");
    expect(
      (
        screen
          .getByLabelText("Patterns to leave out")
          .closest("details") as HTMLDetailsElement
      ).open,
    ).toBe(true);
  });

  it("shows a missing language server as an alert naming the language and install hint", async () => {
    const { client } = clientWith(
      vi.fn(async () => {
        throw new HyllaClientError("tauri", REFUSAL);
      }) as never,
    );
    await renderLauncher(client);
    await ingest("/work/rust-fixture");

    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("rust code needs a language server");
    expect(alert.textContent).toContain(INSTALL_HINT);
    expect(within(alert).getByText(INSTALL_HINT).tagName).toBe("CODE");
  });
});

describe("splitRefusal", () => {
  it("keeps the first line apart and folds nothing away", () => {
    expect(splitRefusal("one\n- two\n- three")).toEqual({
      headline: "one",
      details: ["two", "three"],
    });
    expect(splitRefusal('400 /ingest: {"error":"bad"}')).toEqual({
      headline: "bad",
      details: [],
    });
  });
});
