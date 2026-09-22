// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => []) }));
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (sel: (s: object) => unknown) =>
    sel({ showHidden: false }),
}));
vi.mock("@/modules/workspace", () => ({
  currentWorkspaceEnv: () => "local",
}));

import { CwdBreadcrumb } from "./CwdBreadcrumb";

afterEach(cleanup);

const base = { home: "/home/e", onCd: () => {} };

describe("CwdBreadcrumb without a cwd", () => {
  it("names the session a mirrored tab is attached to", () => {
    render(
      <CwdBreadcrumb {...base} cwd={null} fallbackLabel="Desktop session 3" />,
    );
    expect(screen.getByText("Desktop session 3")).toBeTruthy();
    expect(screen.queryByText("no directory")).toBeNull();
  });

  it("says there is no directory when nothing else names the tab", () => {
    render(<CwdBreadcrumb {...base} cwd={null} />);
    expect(screen.getByText("no directory")).toBeTruthy();
  });

  it("prefers a real cwd over the fallback", () => {
    render(
      <CwdBreadcrumb
        {...base}
        cwd="/w/api"
        fallbackLabel="Desktop session 3"
      />,
    );
    expect(screen.queryByText("Desktop session 3")).toBeNull();
    expect(screen.getByText("api")).toBeTruthy();
  });
});
