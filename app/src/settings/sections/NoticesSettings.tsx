import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  type DeviceNotices,
  type Notices,
  noticesGet,
  noticesSet,
} from "@/modules/notices/api";
import { formatDuration } from "@/modules/notices/text";
import { useEffect, useState } from "react";
import { SettingRow } from "../components/SettingRow";

const LONG_COMMAND_CHOICES = [
  10_000, 30_000, 60_000, 120_000, 300_000, 600_000,
];
const AWAY_CHOICES = [60_000, 120_000, 300_000, 600_000, 900_000, 1_800_000];
const POLL_CHOICES = [5_000, 10_000, 30_000, 60_000];

type Device = "desktop" | "phone";

const KINDS: {
  key: "attention" | "long_command" | "question";
  title: string;
  desktop: string;
  phone: string;
}[] = [
  {
    key: "attention",
    title: "A terminal needs you",
    desktop: "An agent waits for your answer or approval.",
    phone: "An agent waits for your answer or approval.",
  },
  {
    key: "long_command",
    title: "A long command ends",
    desktop: "A command ran at least the time below.",
    phone: "A command ran at least the time below.",
  },
  {
    key: "question",
    title: "A board question or comment",
    desktop: "A question waits for you, or someone comments on a card.",
    phone: "Sent by the board when it is written.",
  },
];

/** The choices shown so far; a hand-edited value stays pickable. */
function withCurrent(choices: number[], current: number): number[] {
  return choices.includes(current)
    ? choices
    : [...choices, current].sort((a, b) => a - b);
}

function TimeSelect({
  label,
  value,
  choices,
  onPick,
}: {
  label: string;
  value: number;
  choices: number[];
  onPick: (ms: number) => void;
}) {
  return (
    <Select value={String(value)} onValueChange={(v) => onPick(Number(v))}>
      <SelectTrigger
        size="sm"
        className="h-8 w-28 text-[0.75rem]"
        aria-label={label}
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {withCurrent(choices, value).map((ms) => (
          <SelectItem key={ms} value={String(ms)} className="text-[0.75rem]">
            {formatDuration(ms)}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

/**
 * Which notices each device gets. The desktop sends them all, so it keeps
 * the phone's choices too, in its settings.db.
 */
export function NoticesSettings() {
  const [notices, setNotices] = useState<Notices | null>(null);
  const [missing, setMissing] = useState(false);
  const [fault, setFault] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    noticesGet().then(
      (view) => {
        if (!alive) return;
        setNotices(view.notices ?? view.shipped);
        setMissing(view.notices === null);
      },
      (e: unknown) => {
        if (alive) setFault(e instanceof Error ? e.message : String(e));
      },
    );
    return () => {
      alive = false;
    };
  }, []);

  const save = (next: Notices) => {
    const before = notices;
    setNotices(next);
    noticesSet(next).then(
      () => {
        setFault(null);
        setMissing(false);
      },
      (e: unknown) => {
        setNotices(before);
        setFault(`Not saved. ${e instanceof Error ? e.message : String(e)}`);
      },
    );
  };

  const setDevice = (device: Device, patch: Partial<DeviceNotices>) => {
    if (!notices) return;
    save({ ...notices, [device]: { ...notices[device], ...patch } });
  };

  const group = (device: Device, heading: string) =>
    notices && (
      <div className="flex flex-col gap-2">
        <span className="text-[0.6875rem] font-medium text-muted-foreground">
          {heading}
        </span>
        {KINDS.map((k) => (
          <SettingRow key={k.key} title={k.title} description={k[device]}>
            <Switch
              aria-label={`${heading}: ${k.title}`}
              checked={notices[device][k.key]}
              onCheckedChange={(v) => setDevice(device, { [k.key]: v })}
            />
          </SettingRow>
        ))}
        <SettingRow
          title="Long means at least"
          description="How long a command runs before it earns a notice."
        >
          <TimeSelect
            label={`${heading}: long means at least`}
            value={notices[device].long_command_ms}
            choices={LONG_COMMAND_CHOICES}
            onPick={(ms) => setDevice(device, { long_command_ms: ms })}
          />
        </SettingRow>
      </div>
    );

  return (
    <div className="flex flex-col gap-3">
      {fault && (
        <p
          role="alert"
          data-tone="error"
          className="text-[0.75rem] text-destructive"
        >
          {fault}
        </p>
      )}
      {missing && (
        <p role="status" className="text-[0.75rem] text-muted-foreground">
          Notices were not set. These are the defaults. Change one to save them.
        </p>
      )}
      {group("desktop", "On this computer")}
      {group("phone", "On your iPhone or iPad")}
      {notices && (
        <>
          <SettingRow
            title="Your device gets notices when you are away"
            description="Away means the screen is locked, or no typing or mouse for this long. A device connected to Hylla always gets them."
          >
            <TimeSelect
              label="Away after"
              value={notices.away_after_ms}
              choices={AWAY_CHOICES}
              onPick={(ms) => save({ ...notices, away_after_ms: ms })}
            />
          </SettingRow>
          <SettingRow
            title="Look for new questions every"
            description="How often this computer checks the board."
          >
            <TimeSelect
              label="Look for new questions every"
              value={notices.question_poll_ms}
              choices={POLL_CHOICES}
              onPick={(ms) => save({ ...notices, question_poll_ms: ms })}
            />
          </SettingRow>
        </>
      )}
    </div>
  );
}
