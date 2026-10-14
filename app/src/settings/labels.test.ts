import { describe, expect, it } from "vitest";
import { SETTING_LABELS, SETTING_TABS } from "./labels";
import { TAB_LABELS } from "./settingsIndex";

describe("the setting names the desktop writes", () => {
  it("name every tab as the Settings window does", () => {
    const tabs = TAB_LABELS as Readonly<Record<string, string>>;
    for (const [id, name] of Object.entries(SETTING_TABS)) {
      expect(tabs[id], id).toBe(name);
    }
  });

  it("give each row the window shows one plain name", () => {
    expect(SETTING_LABELS.attachmentLimit).toBe("Largest attachment");
    expect(SETTING_LABELS.boardSessions).toBe("Sessions listed for");
    for (const name of Object.values(SETTING_LABELS)) {
      expect(name).not.toMatch(/[._]|^\s|\s$/);
    }
  });
});
