import { toast } from "sonner";
import type { PostFailure } from "./api";

/** A rejected system notice as a {@link PostFailure}, whatever was thrown. */
export function postFailure(e: unknown): PostFailure {
  if (
    typeof e === "object" &&
    e !== null &&
    "kind" in e &&
    "message" in e &&
    typeof e.kind === "string" &&
    typeof e.message === "string"
  ) {
    return e as PostFailure;
  }
  return {
    kind: "failed",
    message: e instanceof Error ? e.message : String(e),
  };
}

/**
 * Whether this run already said each standing reason. Notices turned off in
 * System Settings, a run with no notification center, or macOS's ask still
 * open stay so until the person or the build changes it, so saying it on
 * every notice would only repeat it. Shared by every system notice the app
 * posts.
 */
const told = { refused: false, no_centre: false, asking: false };

/**
 * Tells the person that this computer's notice did not show: a standing
 * reason once per run, any other failure each time.
 */
export function sayPostFailure(failure: PostFailure): void {
  if (
    failure.kind === "refused" ||
    failure.kind === "no_centre" ||
    failure.kind === "asking"
  ) {
    if (told[failure.kind]) return;
    told[failure.kind] = true;
  }
  toast.error("This computer's notice did not show.", {
    description: failure.message,
  });
}
