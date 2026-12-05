import type { NoticeTarget } from "@/modules/notices/api";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";

/** Why the desktop's system notice did not show (`PostError` on the wire). */
interface PostFailure {
  kind: "no_centre" | "refused" | "timed_out" | "failed";
  message: string;
}

function postFailure(e: unknown): PostFailure {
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
 * Whether this run already told the person that their System Settings keep
 * Hylla's notices off. That stays true until they change it, so saying it on
 * every notice would only repeat it.
 */
let refusalShown = false;

/**
 * One system notice; a click opens `target`, or only brings Hylla forward.
 * The desktop shows it (`hylla_system_notice`), so every notice the app posts
 * shares one click path and none takes another's clicks. The desktop asks
 * macOS whether Hylla may show notices and says when it may not, so a notice
 * that did not show is a toast the person sees.
 */
export async function osNotify(
  title: string,
  body: string,
  target?: NoticeTarget,
): Promise<void> {
  try {
    await invoke("hylla_system_notice", {
      title,
      body,
      target: target ?? null,
    });
  } catch (e) {
    const failure = postFailure(e);
    console.warn("[hylla] os notification failed:", failure.message);
    if (failure.kind === "refused") {
      if (refusalShown) return;
      refusalShown = true;
    }
    toast.error("This computer's notice did not show.", {
      description: failure.message,
    });
  }
}
