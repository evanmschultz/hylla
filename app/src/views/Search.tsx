import type { JSX } from "solid-js";
import { For, Show, createResource, createSignal } from "solid-js";
import { api } from "../api/client";
import { Alert } from "../ui/Alert";
import { Input } from "../ui/Input";
import { Panel } from "../ui/Panel";
import { Tag } from "../ui/Tag";
import "./Search.css";

async function runSearch(query: string) {
  if (query.trim() === "") {
    return { items: [], next_cursor: null, truncated: false };
  }
  return api.search({
    query,
    fields: [],
    imports: null,
    language: null,
    scope: null,
  });
}

/** Free-text search over `/search`, backed by `hylla_search::search`. */
export function Search(): JSX.Element {
  const [query, setQuery] = createSignal("");
  const [page] = createResource(query, runSearch);

  return (
    <section data-testid="search-view" aria-label="Search">
      <h1>Search</h1>
      <Input
        type="search"
        placeholder="Search nodes by name..."
        aria-label="Search query"
        value={query()}
        onInput={(e) => setQuery(e.currentTarget.value)}
      />
      <Show when={page.state === "ready" || page.state === "errored"}>
        <Show when={page.error}>
          <Alert>Search failed: {(page.error as Error).message}</Alert>
        </Show>
        <Show when={!page.error}>
          <Show
            when={(page()?.items ?? []).length > 0}
            fallback={
              <p class="hy-search__empty">
                {query().trim() === "" ? "Type to search." : "No matches."}
              </p>
            }
          >
            <ul class="hy-search__results">
              <For each={page()?.items ?? []}>
                {(hit) => (
                  <li>
                    <Panel class="hy-search__row">
                      <span class="hy-search__name">{hit.name}</span>
                      <div class="hy-search__meta">
                        <Tag>{hit.kind}</Tag>
                        <Show when={hit.language}>
                          <Tag tone="accent">{hit.language}</Tag>
                        </Show>
                      </div>
                    </Panel>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </Show>
      </Show>
    </section>
  );
}
