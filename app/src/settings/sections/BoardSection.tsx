import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { SectionHeader } from "../components/SectionHeader";
import { AttachmentLimitSetting } from "./AttachmentLimitSetting";
import { BoardArchiveSetting } from "./BoardArchiveSetting";
import { BoardSearchSetting } from "./BoardSearchSetting";
import { BoardDeliverySetting } from "./BoardDeliverySetting";
import { BoardSessionsSetting } from "./BoardSessionsSetting";
import { GroupLabel, OwnSizeSetting } from "./fontRows";

/** The board's text size beside the board's other settings (DL-608 item 1). */
export function BoardSection() {
  const phone = isPhoneBuild();
  return (
    <div className="flex flex-col gap-6">
      <SectionHeader title="Board" description="Cards, files and search." />
      <div className="flex flex-col gap-2">
        <GroupLabel>Text</GroupLabel>
        <OwnSizeSetting surface="board" title="Board text size" />
      </div>
      <BoardDeliverySetting />
      {/* The desktop holds the files and checks their size, and runs every
          board search, the phone's included. */}
      {!phone && (
        <div className="flex flex-col gap-2">
          <GroupLabel>Cards</GroupLabel>
          <AttachmentLimitSetting />
          <BoardSearchSetting />
          <BoardSessionsSetting />
        </div>
      )}
      {/* The desktop owns `work.db`, so it is what archives and cleans up. */}
      {!phone && (
        <div className="flex flex-col gap-2">
          <GroupLabel>Archive</GroupLabel>
          <BoardArchiveSetting />
        </div>
      )}
    </div>
  );
}
