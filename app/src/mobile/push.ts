import type { RpcClient } from "@/lib/remote/rpcClient";
import { invoke } from "@tauri-apps/api/core";

/** `PushRegistration` in `mobile/src-tauri/src/push.rs`. */
type PushRegistration = {
  token: string;
  environment: "sandbox" | "production";
  /** This build's bundle id, the topic a push to the token must name. */
  topic: string;
};

/** The phone shell's command for this install's token. */
export const PUSH_TOKEN = "push_device_token";
/** The desktop's command that keeps it for this phone. */
export const PUSH_REGISTER = "phone_push_register";

/**
 * Why this phone gets no alerts: the person said no (`denied`), or something
 * else stopped it (`failed`, with the reason as it came).
 */
export type PushNotice = { kind: "denied" } | { kind: "failed"; why: string };

/** The words a refusal carried, whatever shape it came in. */
function reasonOf(e: unknown): string {
  if (typeof e === "string") return e;
  const message = (e as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message : String(e);
}

/**
 * Registers this phone for Apple push with the desktop on `link`: the phone
 * shell asks iOS for the device token (and, the first time, the person), then
 * the desktop keeps it for this phone. Run on every link: Apple may hand out a
 * new token at any launch, and the desktop forgets a dead one.
 *
 * Never throws. Returns what the phone must say: nothing when it worked or
 * when the build has no native side, the person's own "no" as `denied`, and
 * any other failure as `failed` with its reason (logged as well).
 */
export async function registerPush(
  link: Pick<RpcClient, "invoke">,
): Promise<PushNotice | null> {
  let registration: PushRegistration;
  try {
    registration = await invoke<PushRegistration>(PUSH_TOKEN);
  } catch (e) {
    const kind = (e as { kind?: unknown } | null)?.kind;
    if (kind === "unsupported") return null;
    if (kind === "denied") return { kind: "denied" };
    console.error("hylla: registering this device for Apple push failed:", e);
    return { kind: "failed", why: reasonOf(e) };
  }
  try {
    await link.invoke<null>(PUSH_REGISTER, registration);
    return null;
  } catch (e) {
    console.error("hylla: the desktop did not keep this device's token:", e);
    return {
      kind: "failed",
      why: `the computer did not keep it: ${reasonOf(e)}`,
    };
  }
}
