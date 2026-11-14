import { AlgoModelsPanel } from "@/settings/sections/AlgoModelsPanel";
import { ConceptThresholdsPanel } from "@/settings/sections/ConceptThresholdsPanel";
import { EmbeddingRoutePanel } from "@/settings/sections/EmbeddingRoutePanel";
import { SectionHeader } from "../components/SectionHeader";

/** Only the models Hylla itself runs; nothing here reads the keychain. */
export function ModelsSection() {
  return (
    <div className="flex flex-col gap-7">
      <SectionHeader
        title="Models"
        description="Models for embeddings and algorithms."
      />
      <EmbeddingRoutePanel />
      <AlgoModelsPanel />
      <ConceptThresholdsPanel />
    </div>
  );
}
