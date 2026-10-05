import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  IOS_TEXT_SIZES,
  type IosTextSize,
  iosTextSizeLabel,
} from "@/modules/settings/phoneTextSizeMax";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { setPhoneTextSizeMax } from "@/modules/settings/store";
import { useState } from "react";
import { SettingRow } from "../components/SettingRow";

const TITLE = "Largest text size";

export function PhoneTextSizeMaxSetting() {
  const size = usePreferencesStore((s) => s.phoneTextSizeMax);
  const fault = usePreferencesStore((s) => s.phoneTextSizeMaxFault);
  const [refused, setRefused] = useState<string | null>(null);
  return (
    <>
      <SettingRow
        title={TITLE}
        description="Text follows iOS Text Size up to this. Above XXXL, some screens do not fit yet."
      >
        <Select
          value={size}
          onValueChange={(v) => {
            setPhoneTextSizeMax(v as IosTextSize).then(
              () => setRefused(null),
              (e: unknown) =>
                setRefused(e instanceof Error ? e.message : String(e)),
            );
          }}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-44 text-[0.75rem]"
            aria-label={TITLE}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {IOS_TEXT_SIZES.map((s) => (
              <SelectItem key={s.id} value={s.id} className="text-[0.75rem]">
                {s.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {(fault || refused) && (
        <p
          role="alert"
          data-tone="error"
          className="flex flex-col text-[0.75rem] text-destructive"
        >
          <span>{refused ? `Not saved. ${refused}` : fault}</span>
          {!refused && (
            <span>Using {iosTextSizeLabel(size)} until you pick one.</span>
          )}
        </p>
      )}
    </>
  );
}
