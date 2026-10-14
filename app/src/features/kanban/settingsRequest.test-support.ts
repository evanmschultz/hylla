/**
 * One settings request on a card, as the desktop's board read carries it
 * (`hylla_fe_api::KanbanSettingsRequest`), for the desktop's and the phone's
 * specs alike.
 */

import type { KanbanFreeCard, KanbanSettingsRequest } from "@/lib/hylla";

/** Who asks, by the session name the board knows them by, as the desktop
 * names the asker everywhere. */
export const ASKER = "orch";

export const SETTINGS_CARD = "hylla.work@main/card/settings-ask";
export const SETTINGS_QUESTION = "hylla.work@main/question/settings-ask";

export const SETTINGS_REQUEST: KanbanSettingsRequest = {
  reason: "Bigger files for the review week.",
  tools: [
    "hylla_settings_attachment_limits_set",
    "hylla_settings_board_sessions_set",
  ],
  changes: [
    {
      setting: "settings · board.attachment_limits",
      field: "value.max_bytes",
      from: "1048576",
      to: "26214400",
      // As `hylla_settings::ShownChange::words` names it.
      words: {
        name: "Largest attachment",
        place: "Settings › Board",
        from: "1 MB",
        to: "25 MB",
      },
    },
    {
      setting: "settings · board.sessions",
      field: "value.shown_days",
      from: null,
      to: "9",
      words: {
        name: "Sessions listed for",
        place: "Settings › Board",
        from: null,
        to: "9 days",
      },
    },
  ],
};

/**
 * The request read after the person changed "Sessions listed for" to 30
 * days in Settings: the desktop says what it holds now, and what it held when
 * asked.
 */
export function staleRequest(): KanbanSettingsRequest {
  const [limit, sessions] = SETTINGS_REQUEST.changes;
  return {
    ...SETTINGS_REQUEST,
    changes: [
      limit,
      {
        ...sessions,
        from: "30",
        words: { ...sessions.words, from: "30 days" },
        asked_from: { from: null, words: null },
      },
    ],
  };
}

/** The card an agent's settings request is asked on. */
export function settingsCard(
  request: KanbanSettingsRequest = SETTINGS_REQUEST,
): KanbanFreeCard {
  return {
    id: SETTINGS_CARD,
    title: "Change 2 settings: Largest attachment, Sessions listed for",
    column: "waiting_on_human",
    branch: null,
    body: `${ASKER} asks to change settings. It waits for your Approve or Deny below.`,
    version: "v1",
    author: ASKER,
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [
      {
        id: SETTINGS_QUESTION,
        author: ASKER,
        title: "Approve changing Largest attachment, Sessions listed for?",
        body: "2 settings would change. Nothing changes until you approve.",
        caused_by: null,
        answers: [],
        settings_request: request,
      },
    ],
    outcomes: [],
  };
}

/** What the desktop answers an accepted decision with. */
export const DECIDED = {
  answer_id: "hylla.work@main/answer/settings-ask",
  run_id: null,
  step_key: null,
  run_status: null,
};
