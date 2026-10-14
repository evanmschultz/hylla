/**
 * The Settings window's own words for the settings an agent may ask to
 * change, taken from the rows that show them, so a settings request on the
 * board meets the person with one name for one setting.
 */

import { ATTACHMENT_LIMIT_TITLE } from "./sections/AttachmentLimitSetting";
import { BOARD_SEARCH_TITLES } from "./sections/BoardSearchSetting";
import {
  BOARD_SESSIONS_TITLE,
  daysLabel,
} from "./sections/BoardSessionsSetting";

export { daysLabel };

export const SETTING_LABELS = {
  attachmentLimit: ATTACHMENT_LIMIT_TITLE,
  boardSessions: BOARD_SESSIONS_TITLE,
  boardSearchOn: BOARD_SEARCH_TITLES.on,
  boardSearchModel: BOARD_SEARCH_TITLES.model,
  boardSearchCloseness: BOARD_SEARCH_TITLES.closeness,
} as const;
