import { Switch } from "@/components/ui/switch";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  setExplorerGitDecorations,
  setShowHidden,
} from "@/modules/settings/store";
import { SectionHeader } from "../components/SectionHeader";
import { SettingRow } from "../components/SettingRow";
import { GroupLabel, OwnSizeSetting } from "./fontRows";
import { SearchMatchSetting } from "./SearchMatchSetting";

/** The sidebar's text size beside the file list's own settings (DL-608 item 1). */
export function SidebarSection() {
  const showHidden = usePreferencesStore((s) => s.showHidden);
  const explorerGitDecorations = usePreferencesStore(
    (s) => s.explorerGitDecorations,
  );
  return (
    <div className="flex flex-col gap-6">
      <SectionHeader title="Sidebar" description="Files and other panels." />
      <div className="flex flex-col gap-2">
        <GroupLabel>Text</GroupLabel>
        <OwnSizeSetting surface="sidebar" title="Sidebar text size" />
      </div>
      <div className="flex flex-col gap-2">
        <GroupLabel>Files</GroupLabel>
        <SettingRow
          title="Show hidden files"
          description="Dotfiles in the tree and search."
        >
          <Switch
            aria-label="Show hidden files"
            checked={showHidden}
            onCheckedChange={(v) => void setShowHidden(v)}
          />
        </SettingRow>
        <SettingRow
          title="Git decorations"
          description="Tint changes, dim ignored files."
        >
          <Switch
            aria-label="Git decorations"
            checked={explorerGitDecorations}
            onCheckedChange={(v) => void setExplorerGitDecorations(v)}
          />
        </SettingRow>
        <SearchMatchSetting />
      </div>
    </div>
  );
}
