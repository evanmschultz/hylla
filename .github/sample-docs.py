"""Sample the Linux docs runner until the step closes stdin (at most one hour)."""

import os
from pathlib import Path
import re
import select
import sys
import time


def cpu(proc):
    with (proc / 'stat').open() as stream:
        name, *fields = stream.readline().split()
    if name != 'cpu':
        raise ValueError('missing aggregate CPU counters')
    ticks = list(map(int, fields[:8]))  # Guest time is already in user and nice.
    return sum(ticks), ticks[4]


def sample(proc, previous):
    current = cpu(proc)
    delta = current[0] - previous[0] if previous else 0
    wait = f'{100 * (current[1] - previous[1]) / delta:.1f}' if delta > 0 and current[1] >= previous[1] else 'n/a'
    mem = dict(re.findall(r'^(MemFree|MemAvailable|SwapTotal|SwapFree):\s+(\d+) kB$', (proc / 'meminfo').read_text(), re.M))
    load = [float(v) for v in (proc / 'loadavg').read_text().split()[:3]]
    stamp = f'{time.time():.3f}'
    if folder := os.environ.get('DOC_REPORT_DIR'):
        with (Path(folder) / 'sample-times').open('a') as times:
            print(stamp, file=times)
    print(f'DOC_SAMPLE unix_s={stamp} load={load} mem_free_kib={mem["MemFree"]} available_kib={mem["MemAvailable"]} swap_total_kib={mem["SwapTotal"]} swap_free_kib={mem["SwapFree"]} iowait_pct={wait}')
    for pid in proc.glob('[0-9]*'):
        if not pid.name.isdecimal():
            continue
        try:
            # After the executable name, field 3 is state and field 24 is RSS.
            _, sep, tail = (pid / 'stat').read_bytes().partition(b' (rustdoc) ')
            if not sep:
                continue
            fields = tail.split()
            state = fields[0].decode('ascii')
            seconds = (int(fields[11]) + int(fields[12])) / os.sysconf('SC_CLK_TCK')
            rss = int(fields[21]) * os.sysconf('SC_PAGE_SIZE') // 1024
            args = (pid / 'cmdline').read_bytes().split(b'\0')
            crate = next((v.decode('ascii') for flag, v in zip(args, args[1:]) if flag == b'--crate-name' and re.fullmatch(rb'[A-Za-z0-9_]+', v)), 'unknown')
            print(f'rustdoc pid={pid.name} crate={crate} state={state} cpu_s={seconds:.2f} rss_kib={rss}')
        except (OSError, ValueError, IndexError):
            continue  # A process can exit during the sample.
    sys.stdout.flush()
    return current


if __name__ == '__main__':
    proc = Path(sys.argv[1])
    previous = None
    for _ in range(120):
        try:
            previous = sample(proc, previous)
        except (OSError, ValueError, KeyError, IndexError):
            sys.exit('Cannot read Linux docs resource counters')
        if select.select([sys.stdin], [], [], 30)[0]:
            break
