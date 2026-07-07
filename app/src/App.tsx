import type { JSX } from "solid-js";
import { Match, Switch, createSignal } from "solid-js";
import { CoverageView } from "./components/Coverage/CoverageView";
import { GraphView } from "./components/Graph/GraphView";
import { IngestPanel } from "./components/Ingest/IngestPanel";
import { Layout } from "./ui/Layout";
import { ArtifactList } from "./views/ArtifactList";
import { Search } from "./views/Search";
import "./styles/global.css";

type ViewId = "artifacts" | "search" | "graph" | "ingest" | "coverage";

const NAV_ITEMS: { id: ViewId; label: string }[] = [
  { id: "artifacts", label: "Artifacts" },
  { id: "search", label: "Search" },
  { id: "graph", label: "Graph" },
  { id: "ingest", label: "Ingest" },
  { id: "coverage", label: "Coverage" },
];

function App(): JSX.Element {
  const [view, setView] = createSignal<ViewId>("artifacts");

  return (
    <Layout
      items={NAV_ITEMS}
      active={view()}
      onSelect={(id) => setView(id as ViewId)}
    >
      <Switch>
        <Match when={view() === "artifacts"}>
          <ArtifactList />
        </Match>
        <Match when={view() === "search"}>
          <Search />
        </Match>
        <Match when={view() === "graph"}>
          <GraphView />
        </Match>
        <Match when={view() === "ingest"}>
          <IngestPanel />
        </Match>
        <Match when={view() === "coverage"}>
          <CoverageView />
        </Match>
      </Switch>
    </Layout>
  );
}

export default App;
