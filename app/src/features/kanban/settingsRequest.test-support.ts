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

/**
 * A timed channel shape, as the desktop reads it for an open request: one
 * setting, one sentence, and how long in parts. `until` is the end.
 */
export function shapeRequest(until: string): KanbanSettingsRequest {
  return {
    reason: null,
    tools: ["hylla_settings_board_channel_shape_set"],
    changes: [
      {
        setting: "settings · board.channel_shape.orch",
        field: "value",
        from: null,
        to: null,
        words: {
          name: "How board items reach orch",
          place: null,
          from: "whole items",
          to: "first line only, up to 200 characters",
          sentence:
            "Now: whole items. Would be: first line only, up to 200 characters.",
        },
      },
    ],
    how_long: {
      session: ASKER,
      length: "10 minutes",
      until,
      returns_to: "whole items",
    },
  };
}

/**
 * A second timed ask, read after a first one landed, as the desktop reads it
 * (`the_second_ask_reads_the_live_first_shape_and_says_it_moved`): Now is the
 * first shape, still running, and the row moved since this was asked.
 */
export function secondAskRequest(until: string): KanbanSettingsRequest {
  const request = shapeRequest(until);
  const [change] = request.changes;
  return {
    ...request,
    changes: [
      {
        ...change,
        words: {
          ...change.words,
          from: "first line only, up to 50 characters",
          sentence:
            "Now: first line only, up to 50 characters. Would be: first line only, up to 200 characters.",
        },
        asked_from: { from: null, words: null },
      },
    ],
  };
}

/** What a late yes reads, as the desktop writes it on the answer and the card. */
export const LATE_YES =
  "This asked for a time that has ended, so nothing changed. The asker can ask again.";

/**
 * The card as the desktop reads it once a late yes is recorded
 * (`a_late_yes_on_a_moved_row_gets_the_time_refusal`): refused, with the
 * refusal as the decision's comment and as the answer's whole words, and the
 * request read as its record.
 */
export function lateYesCard(): KanbanFreeCard {
  const asked = "first line only, up to 200 characters";
  const [change] = shapeRequest("2000-01-01T00:00:00Z").changes;
  const card = settingsCard({
    reason: null,
    tools: ["hylla_settings_board_channel_shape_set"],
    changes: [
      {
        ...change,
        words: {
          name: change.words.name,
          place: null,
          from: null,
          to: asked,
          sentence: `Asked for: ${asked}.`,
        },
      },
    ],
  });
  card.column = "done";
  card.body = LATE_YES;
  card.questions[0].answers = [
    {
      id: DECIDED.answer_id,
      author: "developer",
      body: LATE_YES,
      to: [ASKER],
      settings_decision: { approved: false, comment: LATE_YES, changed: 0 },
    },
  ];
  return card;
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
