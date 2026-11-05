// @vitest-environment jsdom

import { cleanup, render, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, expect, it, vi } from "vitest";
import { useExplorerFileDrop } from "./useExplorerFileDrop";

function Drop() {
  useExplorerFileDrop({
    rootPath: "/fixture",
    isDir: () => true,
    onCopied: () => {},
  });
  return null;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("shows a named drop error instead of throwing when native metadata is missing", async () => {
  const shown = vi.spyOn(toast, "error");
  render(<Drop />);
  await waitFor(() =>
    expect(shown).toHaveBeenCalledWith(
      "Dropped files cannot be received. Try opening the folder again.",
    ),
  );
});
