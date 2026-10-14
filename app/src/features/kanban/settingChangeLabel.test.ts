import { SETTING_LABELS } from "@/settings/labels";
import { describe, expect, it } from "vitest";
import { labelChange } from "./settingChangeLabel";

describe("a settings change in the person's words", () => {
  it("uses the Settings window's own name, place and value words", () => {
    expect(
      labelChange({
        setting: "settings · board.search",
        field: "value.embeddings",
        from: "false",
        to: "true",
      }),
    ).toEqual({
      name: SETTING_LABELS.boardSearchOn,
      where: "Settings › Board",
      from: "Off",
      to: "On",
    });
    expect(
      labelChange({
        setting: "settings · board.attachment_limits",
        field: "value.max_bytes",
        from: null,
        to: "5242880",
      }),
    ).toMatchObject({ name: "Largest attachment", from: null, to: "5 MB" });
  });

  it("names a setting with no Settings row from its key, never as a raw path", () => {
    const model = labelChange({
      setting: "settings · models.summaries",
      field: "value.max_input_tokens",
      from: "8192",
      to: "4096",
    });
    expect(model).toEqual({
      name: "Model summaries: max input tokens",
      where: "Settings › Models",
      from: "8192",
      to: "4096",
    });
    const policy = labelChange({
      setting: "settings · enrichment.claim_policy",
      field: "value.lease_ms",
      from: "1",
      to: "2",
    });
    expect(policy.name).toBe("Enrichment claim policy · lease ms");
    expect(policy.where).toBeNull();
    const harness = labelChange({
      setting: "harness profiles · claude",
      field: "argv",
      from: '["claude"]',
      to: '["claude","-p"]',
    });
    expect(harness).toMatchObject({
      name: "Harness profiles: claude · argv",
      where: "Settings › Harnesses",
    });
    for (const label of [model, policy, harness]) {
      expect(label.name).not.toMatch(/value\.|\w\.\w|_/);
    }
  });
});
