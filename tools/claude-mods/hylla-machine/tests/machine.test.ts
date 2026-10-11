import { describe, expect, mock, test } from 'claude-code/testing'
import type { Engine } from 'claude-code/testing'
import type { On } from 'claude-code'

import { judge, newlyOver, parseFreeGiB, parseLoad, readSettings } from '../hooks/machine'

const SYSCTL = '{ 29.22 91.36 69.76 }\n'
const UPTIME = '21:55  up 6 days, 12:15, 4 users, load averages: 29.22 91.36 69.76\n'
const DF_ROOT = [
  'Filesystem     1024-blocks      Used Available Capacity  Mounted on',
  '/dev/disk3s1s1   971350180  13337648 243117172     6%    /',
].join('\n')
const KIB_PER_GIB = 1024 * 1024

describe('parsing', () => {
  test('load from sysctl and from uptime', () => {
    expect(parseLoad(SYSCTL)).toBe(29.22)
    expect(parseLoad(UPTIME)).toBe(29.22)
    expect(parseLoad(' 10:00:00 up 2 days,  load average: 3.50, 2.00, 1.00')).toBe(3.5)
    expect(parseLoad('nonsense')).toBeUndefined()
  })

  test('free space from df -k -P, a device name with spaces included', () => {
    expect(parseFreeGiB(DF_ROOT)?.toFixed(2)).toBe((243117172 / KIB_PER_GIB).toFixed(2))
    const spaced = 'Filesystem 1024-blocks Used Available Capacity Mounted on\nmap auto_home 0 0 0 100% /System/Volumes/Data/home'
    expect(parseFreeGiB(spaced)).toBe(0)
    expect(parseFreeGiB('')).toBeUndefined()
  })

  test('options: defaults, a volume list, and plain errors', () => {
    expect(readSettings({})).toEqual({ intervalMs: 5000, volumes: ['/'], limits: { load: 36, floorGiB: 20 } })
    expect(readSettings({ volumes: ' /, /Volumes/HyllaBuild ,' })).toMatchObject({
      volumes: ['/', '/Volumes/HyllaBuild'],
    })
    expect(readSettings({ volumes: ' , ' })).toMatch(/at least one volume/)
    expect(readSettings({ interval_seconds: 0 })).toMatch(/1 second or more/)
  })

  test('alert only past a level', () => {
    const limits = { load: 36, floorGiB: 20 }
    const calm = judge({ load: 4, volumes: [{ path: '/', freeGiB: 200 }] }, limits)
    expect(calm.alert).toBeUndefined()
    expect(calm.over).toEqual([])
    expect(calm.status).toBe('Load 4.0  ·  / 200 GiB free')

    const strained = judge({ load: 40.06, volumes: [{ path: '/', freeGiB: 12.34 }] }, limits)
    expect(strained.over).toEqual(['load', 'volume:/'])
    expect(strained.alert).toBe('Machine under strain: load 40.1 is over 36; / has 12.3 GiB free, under 20 GiB.')
    expect(strained.status).toBe('Load 40.1 (over 36)  ·  / 12.3 GiB free (under 20)')

    const failed = judge({ loadError: 'read failed (x)', volumes: [{ path: '/nope', error: 'read failed (df exit 1)' }] }, limits)
    expect(failed.alert).toBeUndefined()
    expect(failed.status).toBe('Load: read failed (x)  ·  /nope: read failed (df exit 1)')
  })

  test('only new crossings are new', () => {
    expect(newlyOver(['load'], ['load', 'volume:/'])).toEqual(['volume:/'])
    expect(newlyOver(['load'], [])).toEqual([])
  })
})

type Machine = { load: string; freeKiB: number; missing: string[] }

/** Answers the machine's commands and records what the mod shows. */
function world(on: On, machine: Machine) {
  const statuses: (string | undefined)[] = []
  const toasts: string[] = []
  const argvs: string[][] = []
  on('process.run', ($, e) => {
    argvs.push([...e.argv])
    expect(e.init?.timeoutMs, 'every outside call has a timeout').toBeGreaterThan(0)
    if (e.argv[0] === 'sysctl') return { value: run(0, machine.load) }
    if (e.argv[0] === 'df') {
      const path = e.argv[e.argv.length - 1] ?? ''
      if (machine.missing.includes(path)) return { value: run(1, '', `df: ${path}: No such file or directory\n`) }
      return { value: run(0, `Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/x 1 1 ${machine.freeKiB} 6% ${path}\n`) }
    }
    return { deny: `unexpected command ${e.argv.join(' ')}` }
  })
  on('ui.status', ($, e) => {
    statuses.push(e.text)
    return { value: undefined }
  })
  on('ui.toast', ($, e) => {
    toasts.push(e.text)
    return { value: undefined }
  })
  on('session.start', ($, e) => ({ cwd: e.cwd }))
  on('prompt.compose', () => ({ sections: [{ id: 'intro', text: 'You are Claude Code.', scope: 'shared' as const }] }))
  return { statuses, toasts, argvs }
}

function run(exitCode: number, stdout: string, stderr = '') {
  return { exitCode, stdout, stderr, isStdoutTruncated: false, isStderrTruncated: false }
}

async function compose($: Engine) {
  const result = await $.prompt.compose({
    model: 'test-model',
    promptModel: 'test-model',
    surfaces: ['terminal'],
    tools: [],
    outputStyle: null,
    traits: [],
  })
  return result.sections
}

describe('engine', () => {
  test('status line, then one alert line and one toast only while over', async ($, on) => {
    const clock = mock.clock(on, { now: 0 })
    const machine: Machine = { load: '{ 4.00 3.00 2.00 }', freeKiB: 200 * KIB_PER_GIB, missing: [] }
    const seen = world(on, machine)
    await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })

    expect(seen.statuses.at(-1)).toBe('Load 4.0  ·  / 200 GiB free')
    expect(seen.argvs).toContainEqual(['sysctl', '-n', 'vm.loadavg'])
    expect(seen.argvs).toContainEqual(['df', '-k', '-P', '/'])
    expect((await compose($)).map(one => one.id)).toEqual(['intro'])
    expect(seen.toasts).toEqual([])

    machine.load = '{ 40.00 30.00 20.00 }'
    await clock.advance(5000)
    expect(seen.statuses.at(-1)).toBe('Load 40.0 (over 36)  ·  / 200 GiB free')
    const sections = await compose($)
    expect(sections.map(one => one.id)).toEqual(['intro', 'hylla-machine:alert'])
    expect(sections[1]).toEqual({
      id: 'hylla-machine:alert',
      text: 'Machine under strain: load 40.0 is over 36.',
      scope: 'session',
    })
    expect(seen.toasts).toEqual(['Machine: load 40.0 is over 36'])

    await clock.advance(5000)
    expect(seen.toasts, 'no second toast while still over').toHaveLength(1)

    machine.load = '{ 2.00 3.00 2.00 }'
    await clock.advance(5000)
    expect((await compose($)).map(one => one.id)).toEqual(['intro'])
    expect(seen.statuses.at(-1)).toBe('Load 2.0  ·  / 200 GiB free')
  })

  test('declared limits and volumes: a low listed volume alerts', {
    options: { volumes: '/,/Volumes/HyllaBuild', free_floor_gib: 50, load_alert: 100, interval_seconds: 2 },
  }, async ($, on) => {
    const clock = mock.clock(on, { now: 0 })
    const machine: Machine = { load: '{ 40.00 1.00 1.00 }', freeKiB: 30 * KIB_PER_GIB, missing: [] }
    const seen = world(on, machine)
    await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
    expect(seen.statuses.at(-1)).toBe(
      'Load 40.0  ·  / 30.0 GiB free (under 50)  ·  /Volumes/HyllaBuild 30.0 GiB free (under 50)',
    )
    const line = (await compose($)).find(one => one.id === 'hylla-machine:alert')?.text
    expect(line).toBe(
      'Machine under strain: / has 30.0 GiB free, under 50 GiB; /Volumes/HyllaBuild has 30.0 GiB free, under 50 GiB.',
    )
    const runs = seen.argvs.length
    await clock.advance(2000)
    expect(seen.argvs.length, 'the declared interval drives the refresh').toBeGreaterThan(runs)
  })

  test('a failed read is a plain line, never silence, and never an alert', {
    options: { volumes: '/nope' },
  }, async ($, on) => {
    mock.clock(on, { now: 0 })
    const machine: Machine = { load: 'garbage', freeKiB: 0, missing: ['/nope'] }
    const seen = world(on, machine)
    on('process.run', { argv: ['uptime'] }, () => ({ value: run(1, '') }))
    await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
    expect(seen.statuses.at(-1)).toMatch(/^Load: read failed .*  ·  \/nope: read failed \(df exit 1: df: \/nope: No such file or directory\)$/)
    expect((await compose($)).map(one => one.id)).toEqual(['intro'])
  })

  test('a bad option is said on the status line', { options: { volumes: ' ' } }, async ($, on) => {
    const seen = world(on, { load: '', freeKiB: 0, missing: [] })
    await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
    expect(seen.statuses).toEqual(['Machine: list at least one volume, such as /.'])
    expect(seen.argvs).toEqual([])
  })
})
