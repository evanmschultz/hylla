#!/bin/zsh
cd /Users/evanschultz/Developer/hylla/hylla/main || exit 9
export CARGO_TARGET_DIR=/private/tmp/hylla-gate
for f in 'test(composite_name_survives_an_interior_nul)' 'test(composite_name_survives_an_interior_nul) + test(composite)' 'test(composite) + test(profile_name) + test(typed_name) + test(prompt_group)' 'test(composite_ddl) + test(opaque_name_stores_and_the_column_defaults_to_nothing)' 'test(util::tests)' 'test(composite)' 'test(profile_name)' 'test(prompt_group)' 'test(composite) + test(profile_name) + test(prompt_group) + test(util::tests)' 'test(composite|profile_name)' 'test(composite) + test(profile_name)'; do
  out=$(cargo nextest list --manifest-path Cargo.toml -p hylla-settings -E "$f" --message-format oneline 2>&1)
  ec=$?
  n=$(print -r -- "$out" | rg -c '^hylla[-_]settings')
  echo "[$f] exit=$ec count=${n:-0}"
done
# ignored-test listing control on hylla-doc
echo "--- ignored control hylla-doc, default run-ignored"
cargo nextest list --manifest-path Cargo.toml -p hylla-doc -E 'test(loader)' --message-format oneline 2>&1 | rg -v '^\s*(Compiling|Finished|Blocking|warning)'
echo "--- ignored control hylla-doc, --run-ignored all"
cargo nextest list --manifest-path Cargo.toml -p hylla-doc -E 'test(loader)' --run-ignored all --message-format oneline 2>&1 | rg -v '^\s*(Compiling|Finished|Blocking|warning)'
