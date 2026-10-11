import { describe, expect, test } from 'claude-code/testing'

import { fitBand, figureText } from '../hooks/band'
import type { Figure } from '../hooks/band'
import { judge, newlyOver, parseLoad, parseSpace, readSettings } from '../hooks/machine'

const SYSCTL = '{ 29.22 91.36 69.76 }\n'
const UPTIME = '21:55  up 6 days, 12:15, 4 users, load averages: 29.22 91.36 69.76\n'
const DF_ROOT = [
  'Filesystem     1024-blocks      Used Available Capacity  Mounted on',
  '/dev/disk3s1s1   971350180  13337648 243117172     6%    /',
].join('\n')
const KIB_PER_GIB = 1024 * 1024

describe('machine parsing', () => {
  test('load from sysctl and from uptime', () => {
    expect(parseLoad(SYSCTL)).toBe(29.22)
    expect(parseLoad(UPTIME)).toBe(29.22)
    expect(parseLoad(' 10:00:00 up 2 days,  load average: 3.50, 2.00, 1.00')).toBe(3.5)
    expect(parseLoad('nonsense')).toBeUndefined()
  })

  test('free and total space from df -k -P, a device name with spaces included', () => {
    const root = parseSpace(DF_ROOT)
    expect(root?.freeGiB.toFixed(2)).toBe((243117172 / KIB_PER_GIB).toFixed(2))
    expect(root?.totalGiB.toFixed(2)).toBe((971350180 / KIB_PER_GIB).toFixed(2))
    const spaced = 'Filesystem 1024-blocks Used Available Capacity Mounted on\nmap auto_home 0 0 0 100% /System/Volumes/Data/home'
    expect(parseSpace(spaced)).toEqual({ freeGiB: 0, totalGiB: 0 })
    expect(parseSpace('')).toBeUndefined()
  })

  test('options: defaults, a volume list, and plain errors', () => {
    expect(readSettings({})).toEqual({ intervalMs: 5000, volumes: ['/'], limits: { load: 36, floorGiB: 20 } })
    expect(readSettings({ volumes: ' /, /Volumes/HyllaBuild ,' })).toMatchObject({
      volumes: ['/', '/Volumes/HyllaBuild'],
    })
    expect(readSettings({ volumes: ' , ' })).toMatch(/at least one volume/)
    expect(readSettings({ interval_seconds: 0 })).toMatch(/1 second or more/)
  })

  test('alert only past a level, never on a failed read', () => {
    const limits = { load: 36, floorGiB: 20 }
    const calm = judge({ load: 4, volumes: [{ path: '/', freeGiB: 200 }] }, limits)
    expect(calm.alert).toBeUndefined()
    expect(calm.over).toEqual([])

    const strained = judge({ load: 40.06, volumes: [{ path: '/', freeGiB: 12.34 }] }, limits)
    expect(strained.over).toEqual(['load', 'volume:/'])
    expect(strained.alert).toBe('Machine under strain: load 40.1 is over 36; / has 12.3 GiB free, under 20 GiB.')

    const failed = judge({ loadError: 'read failed (x)', volumes: [{ path: '/nope', error: 'read failed' }] }, limits)
    expect(failed.alert).toBeUndefined()
  })

  test('only new crossings are new', () => {
    expect(newlyOver(['load'], ['load', 'volume:/'])).toEqual(['volume:/'])
    expect(newlyOver(['load'], [])).toEqual([])
  })
})

describe('band fitting', () => {
  const calm = (key: string, label: string, value: string, rank: number, reset?: string): Figure => ({
    key,
    label,
    value,
    loudness: 'ok',
    word: 'high',
    rank,
    reset,
  })

  test('a mark shows only past a level, long or short by stage', () => {
    const figure = calm('ctx', 'ctx', '43%', 0)
    expect([0, 1, 2, 3].map(stage => figureText(figure, stage))).toEqual(['ctx 43%', 'ctx 43%', 'ctx 43%', '43%'])
    const loud: Figure = { ...figure, loudness: 'warn' }
    expect([0, 2, 3].map(stage => figureText(loud, stage))).toEqual(['ctx 43% (high)', 'ctx 43%!', '43%!'])
    const fault: Figure = { ...figure, value: '?', loudness: 'fault' }
    expect(figureText(fault, 0)).toBe('ctx ?')
  })

  test('the first figure always stays, however narrow', () => {
    const figures = [calm('ctx', 'ctx', '43%', 0), calm('5h', '5h', '8%', 1, '2h 10m')]
    expect(fitBand(figures, 3, '▸ ').pieces.map(piece => piece.text)).toEqual(['43%'])
  })
})
