// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  LoadError,
  THREAD_OLD,
  THREAD_WAITING,
  THREAD_WAITING_WHY,
} from "./LoadError";

const ID = "kanban-card-thread-error";
const retry = () => {};

describe("LoadError", () => {
  afterEach(cleanup);

  it("says a failure and offers Try again when nothing waits", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error="no link"
        onRetry={retry}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(THREAD_OLD);
    expect(alert.textContent).toContain("no link — retrying…");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("says a wait as a status, not an error, with no button", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error={null}
        waiting
        onRetry={retry}
      />,
    );
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(`${THREAD_WAITING}${THREAD_WAITING_WHY}`);
    expect(screen.getByTestId(ID).dataset.tone).toBe("status");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says a failure that still waits with no Try again and no retrying", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error="no link"
        waiting
        onRetry={retry}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe(
      `${THREAD_OLD}no link. Still waiting for an answer.`,
    );
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says nothing when nothing failed and nothing waits", () => {
    render(<LoadError testId={ID} title={THREAD_OLD} error={null} />);
    expect(screen.queryByTestId(ID)).toBeNull();
  });
});
