# Hylla compatibility Justfile.
#
# Mage is the primary tracked automation surface going forward.
# These recipes remain only as a small migration shim for existing local habits.
# Do not add new public behavior here; add or adjust Mage targets instead.

MAGE_VERSION := "v1.17.0"

default:
    @mage -l

bootstrap:
    @go install github.com/magefile/mage@{{ MAGE_VERSION }}
    @mage bootstrap

build:
    @mage build

run:
    @mage run

dev:
    @mage dev

fix:
    @mage fix

check:
    @mage check

check-ci:
    @mage check

check-llm:
    @mage checkLive

test-pkg path:
    @mage checkPkg "{{ path }}"

test-pkg-run path run:
    @HYLLA_TEST_RUN="{{ run }}" mage checkPkg "{{ path }}"

inspect-graph:
    @HYLLA_INSPECT_ENRICHMENT_MODE=full_enrichment mage inspect

inspect-graph-llm summary_provider="openai":
    @HYLLA_SUMMARY_PROVIDER="{{ summary_provider }}" HYLLA_INSPECT_ENRICHMENT_MODE=full_enrichment mage inspect

tui-golden:
    @mage ui:golden

tui-golden-update:
    @HYLLA_UI_GOLDEN_UPDATE=1 mage ui:golden

tui-vhs dir=".tmp/vhs-artifacts" run="TestTUIVHS_":
    @HYLLA_TUI_VHS_ARTIFACT_DIR="{{ dir }}" HYLLA_TUI_VHS_RUN="{{ run }}" mage ui:vhs
