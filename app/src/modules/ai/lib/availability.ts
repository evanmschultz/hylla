/**
 * False on every build Hylla ships, desktop and phone. The in-app chat calls model APIs
 * straight from keychain keys, so its runs skip harness agents, lagom and the
 * audit log that every other Hylla agent goes through. The code stays: it is
 * the base for a later agent that may change only the front end.
 *
 * A build-time value (`VITE_HYLLA_AI_CHAT`, declared in `vite.config.ts`,
 * `off` unless a builder declares `on`), so each bundle drops the chat paths
 * rather than carrying them switched off. Every UI entry point checks it.
 */
export const AI_CHAT_ON_THIS_BUILD: boolean =
  import.meta.env.VITE_HYLLA_AI_CHAT === "on";

export class AiChatUnavailable extends Error {
  override readonly name = "AiChatUnavailable";

  constructor(readonly command: string) {
    super(`the AI chat is not part of this build: refusing \`${command}\``);
  }
}
