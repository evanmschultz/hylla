"""Exercise the macOS job's actual report with synthetic Cargo stderr."""
import os
from pathlib import Path
import subprocess
import tempfile
from textwrap import dedent

workflow = (Path(__file__).parent / 'workflows/hosted-gate.yml').read_text()
step = workflow.split('            - name: Why cargo rebuilds\n', 1)[1]
script = dedent(step.split('              run: |\n', 1)[1].split('\n            #', 1)[0])
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    fake = root / 'cargo'
    fake.write_text('''#!/bin/sh
mkdir -p target/debug/build/example/aaaaaaaaaaaaaaaa/fingerprint || exit 1
printf '%s\\n' 'cargo::compiler::fingerprint: fingerprint at: example' 'cargo::compiler::fingerprint: fingerprint dirty for example v1' 'cargo::compiler::fingerprint: dirty: EnvVarChanged { name: "FIXTURE_NAME", old_value: Some("before-sentinel"), new_value: Some("after-sentinel") }' >&2
''')
    fake.chmod(0o700)
    (root / '.github').symlink_to(Path(__file__).resolve().parent)
    digest = '0123456789abcdef'
    for path in (f'debug/.fingerprint/example-{digest}', f'debug/build/example/{digest}/fingerprint',
                 f'debug/build/example-extra/{digest}/fingerprint', 'debug/build/example/bad/fingerprint',
                 f'release/build/example/{digest}/fingerprint'):
        (root / 'target' / path).mkdir(parents=True)
    (root / 'target/unsafe-sentinel').symlink_to(root / 'target/debug')
    summary = root / 'summary'
    env = dict(os.environ, PATH=f'{tmp}:{os.environ["PATH"]}', PROBES='example', PACKAGES='example',
               RUNNER_TEMP=tmp, GITHUB_WORKSPACE=tmp, GITHUB_STEP_SUMMARY=str(summary))
    result = subprocess.run(['bash', '-c', script], cwd=tmp, env=env, capture_output=True,
                            text=True, check=True)
    for report in (result.stdout, summary.read_text()):
        assert 'EnvVarChanged(FIXTURE_NAME)' in report, 'missing changed variable name'
        assert 'before-sentinel' not in report and 'after-sentinel' not in report, 'leaked values'
        assert '| example | 3 | 4 |' in report, 'wrong restored or built count for mixed layouts'
        assert '4 fingerprint directories after restore' in report

    nightly = (Path(__file__).parent / 'workflows/nightly.yml').read_text()
    step = nightly.split('            - name: Cache contents\n', 1)[1]
    script = dedent(step.split('              run: |\n', 1)[1].split('\n            - name:', 1)[0])
    env['PACKAGES'] = 'example-extra'
    summary.unlink()
    result = subprocess.run(['bash', '-c', script], cwd=tmp, env=env, capture_output=True,
                            text=True, check=True)
    for report in (result.stdout, summary.read_text()):
        assert '5 fingerprint directories' in report
        assert '| example | 4 |' in report and '| example-extra | 1 |' in report
        assert 'unsafe-sentinel' not in report
