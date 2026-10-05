import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  isSearchMatch,
  SEARCH_MATCHES,
  type SearchMatch,
} from "@/modules/explorer/lib/searchMatch";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { setExplorerSearchMatch } from "@/modules/settings/store";
import { SettingRow } from "../components/SettingRow";

const LABEL: Record<SearchMatch, string> = {
  fuzzy: "Fuzzy",
  consecutive: "Side by side",
};

/** How the file search matches what is typed: fuzzy, or letters together. */
export function SearchMatchSetting() {
  const match = usePreferencesStore((s) => s.explorerSearchMatch);
  return (
    <SettingRow
      title="Search matching"
      description="Fuzzy finds the letters in order, with gaps. Side by side finds them together."
    >
      <Select
        value={match}
        onValueChange={(v) => {
          if (isSearchMatch(v)) void setExplorerSearchMatch(v);
        }}
      >
        <SelectTrigger
          aria-label="Search matching"
          data-testid="explorer-search-match"
          className="h-8 w-36 text-[0.75rem]"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {SEARCH_MATCHES.map((m) => (
            <SelectItem key={m} value={m} className="text-[0.75rem]">
              {LABEL[m]}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </SettingRow>
  );
}
