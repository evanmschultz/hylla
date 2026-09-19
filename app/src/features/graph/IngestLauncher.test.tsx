// @vitest-environment jsdom

import { type HyllaClient, HyllaClientError } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { IngestLauncher } from "./GraphPage";

afterEach(cleanup);

const INSTALL_HINT = "rustup component add rust-analyzer";

// `LanguageServerMissing`'s Display, as the desktop IPC delivers it.
const REFUSAL = `ingest refused: \`rust\` code needs a language server and none can run; \`rust-analyzer\` (No such file or directory (os error 2)): install it with \`${INSTALL_HINT}\``;

describe("IngestLauncher", () => {
  it("shows a missing language server as an alert naming the language and install hint", async () => {
    const ingestStart = vi.fn(async () => {
      throw new HyllaClientError("tauri", REFUSAL);
    });
    const client = {
      trustCheck: vi.fn(async () => "trusted" as const),
      ingestStart,
    } as unknown as HyllaClient;

    render(<IngestLauncher client={client} />);
    fireEvent.change(screen.getByLabelText("Repository path to ingest"), {
      target: { value: "/work/rust-fixture" },
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId("ingest-submit"));
    });

    expect(ingestStart).toHaveBeenCalledTimes(1);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("`rust` code needs a language server");
    expect(alert.textContent).toContain(INSTALL_HINT);
  });
});
