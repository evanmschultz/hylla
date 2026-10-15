import { describe, expect, it } from "vitest";
import {
  MODEL_FIELD_LABELS,
  modelSlotName,
  SETTING_LABELS,
  SETTING_TABS,
} from "./labels";
import table from "./settingLabels.json";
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

  it("name each model slot as the desktop's table does, never by its id", () => {
    const examples: Readonly<Record<string, string>> =
      table.model_name_examples;
    expect(Object.keys(examples).length).toBeGreaterThan(3);
    for (const [id, name] of Object.entries(examples)) {
      expect(modelSlotName(id), id).toBe(name);
      expect(modelSlotName(id)).not.toMatch(/_/);
    }
    expect(modelSlotName("embed_content")).toBe("Content embedding model");
  });

  it("label each model slot field in plain words, from the one table", () => {
    expect(MODEL_FIELD_LABELS.embedding_dim).toBe("Embedding size");
    expect(MODEL_FIELD_LABELS.model).toBe("Model");
    for (const name of Object.values(MODEL_FIELD_LABELS)) {
      expect(name).not.toMatch(/[._]|\bdim\b|^\s|\s$/);
    }
  });
});
