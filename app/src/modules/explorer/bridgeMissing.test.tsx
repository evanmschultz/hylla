// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { FileExplorer } from "./FileExplorer";

afterEach(cleanup);

it("shows a named filesystem-watch error when the desktop bridge is missing", async () => {
  render(<FileExplorer rootPath="/fixture" onOpenFile={() => {}} />);
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toBe(
    "File changes could not be watched. Try opening the folder again.",
  );
  expect(alert.closest('[role="tree"]')).toBeNull();
  expect(screen.getAllByRole("alert")).toHaveLength(1);
});
