import { invoke } from "@tauri-apps/api/core";

/** One device's choices — mirror of `hylla_settings::DeviceNotices`. */
export type DeviceNotices = {
  attention: boolean;
  long_command: boolean;
  question: boolean;
  long_command_ms: number;
};

/** Every device's choices — mirror of `hylla_settings::Notices`. */
export type Notices = {
  desktop: DeviceNotices;
  phone: DeviceNotices;
  away_after_ms: number;
  question_poll_ms: number;
};

export type NoticesView = { notices: Notices | null; shipped: Notices };

export type NoticeKind = "attention" | "long_command" | "question";

/** What a tap opens — mirror of `notices::NoticeTarget`. */
export type NoticeTarget =
  | { kind: "terminal"; tabId: number; leafId: number; session: number | null }
  | { kind: "question"; questionId: string };

export type NoticeRequest = {
  kind: NoticeKind;
  title: string;
  body: string;
  durationMs: number | null;
  target: NoticeTarget;
  windowFocused: boolean;
  looking: boolean;
  /** A private tab: fixed words only, and nothing reaches the phone. */
  private: boolean;
  /** A terminal's wait that is its agent's idle prompt: nothing was asked. */
  idle: boolean;
};

export type DesktopRoute = "system" | "in_app" | "seen" | "off" | "short";
export type PhoneRoute =
  | "sent"
  | "desktop_in_use"
  | "off"
  | "short"
  | "by_board"
  | "covered"
  | "private"
  | "sink_off"
  | "failed";

/** Why a system notice did not show — mirror of `notices::PostError`. */
export type PostFailure = {
  kind: "no_centre" | "refused" | "asking" | "timed_out" | "failed";
  message: string;
};

export type NoticeOutcome = {
  desktop: DesktopRoute;
  /**
   * The system notice was due and could not be shown. The phone's route is
   * attempted all the same.
   */
  desktopError: PostFailure | null;
  phone: PhoneRoute;
  phoneError: string | null;
  /**
   * The phone was due this wait, but the desktop could not read whether a
   * board question already covered it, so it pushed without that check.
   */
  boardUnchecked: boolean;
};

/** `NOTICE_OPEN_EVENT` in `src-tauri/src/notices/mod.rs`. */
export const NOTICE_OPEN_EVENT = "hylla:notice-open";

/** `NOTICE_LOST_EVENT` in `src-tauri/src/notices/mod.rs`. */
export const NOTICE_LOST_EVENT = "hylla:notice-lost";

/** Why a clicked notice has nothing to open — mirror of `notices::LostReason`. */
export type LostReason = "earlier_launch" | "too_old";

/** `NOTICES_CHANGED_EVENT` in `src-tauri/src/notices/mod.rs`. */
export const NOTICES_CHANGED_EVENT = "hylla:notices-changed";

export function noticesGet(): Promise<NoticesView> {
  return invoke<NoticesView>("hylla_notices_get");
}

export type NoticeReadSync = { sync: boolean };

export function noticeReadSyncGet(): Promise<{
  preference: NoticeReadSync | null;
}> {
  return invoke("hylla_notice_read_sync_get");
}

export function noticeReadSyncSet(preference: NoticeReadSync): Promise<void> {
  return invoke("hylla_notice_read_sync_set", { preference });
}

export function noticesSet(notices: Notices): Promise<void> {
  return invoke<void>("hylla_notices_set", { notices });
}

export function noticePost(request: NoticeRequest): Promise<NoticeOutcome> {
  return invoke<NoticeOutcome>("hylla_notice_post", { request });
}
