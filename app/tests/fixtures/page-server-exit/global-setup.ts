import { watchPageServerForRun } from "../../page-server-watch";

/** Watches this run's page server; the stop returned is its teardown. */
export default function globalSetup(): () => void {
  const failureFile = process.env.XTASK_E2E_PAGE_SERVER_FAILURE;
  if (!failureFile) {
    throw new Error("page-server control requires its own failure output path");
  }
  return watchPageServerForRun(failureFile);
}
