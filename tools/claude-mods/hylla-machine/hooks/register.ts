import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { MachineReading, MachineVolume } from '../types'
import { failText, judge, newlyOver, parseFreeGiB, parseLoad, readSettings } from './machine'
import type { Settings } from './machine'

/** Each outside call ends within this, so a stuck command never holds the status line. */
const CALL_TIMEOUT_MS = 3000

const reading = atom({ plugin: 'hylla-machine', key: 'reading' } as const, null)
const alert = atom({ plugin: 'hylla-machine', key: 'alert' } as const, null)
const over = atom({ plugin: 'hylla-machine', key: 'over' } as const, [])

let isReading = false

async function readLoad($: EngineInterface): Promise<Pick<MachineReading, 'load' | 'loadError'>> {
  let firstError = ''
  try {
    const run = await $.process.run(['sysctl', '-n', 'vm.loadavg'], { timeoutMs: CALL_TIMEOUT_MS })
    const load = run.exitCode === 0 ? parseLoad(run.stdout) : undefined
    if (load !== undefined) return { load }
    firstError = `sysctl exit ${run.exitCode}`
  } catch (error) {
    firstError = failText('sysctl', error)
  }
  try {
    const run = await $.process.run(['uptime'], { timeoutMs: CALL_TIMEOUT_MS })
    const load = run.exitCode === 0 ? parseLoad(run.stdout) : undefined
    if (load !== undefined) return { load }
    return { loadError: `read failed (${firstError}; uptime exit ${run.exitCode})` }
  } catch (error) {
    return { loadError: `read failed (${firstError}; ${failText('uptime', error)})` }
  }
}

async function readVolume($: EngineInterface, path: string): Promise<MachineVolume> {
  try {
    const run = await $.process.run(['df', '-k', '-P', path], { timeoutMs: CALL_TIMEOUT_MS })
    if (run.exitCode !== 0) {
      const why = run.stderr.trim().split('\n')[0] ?? ''
      return { path, error: `read failed (df exit ${run.exitCode}${why === '' ? '' : `: ${why.slice(0, 120)}`})` }
    }
    const freeGiB = parseFreeGiB(run.stdout)
    return freeGiB === undefined ? { path, error: 'read failed (df output not understood)' } : { path, freeGiB }
  } catch (error) {
    return { path, error: failText('df', error) }
  }
}

async function tick($: EngineInterface, settings: Settings): Promise<void> {
  if (isReading) return
  isReading = true
  try {
    const [load, volumes] = await Promise.all([
      readLoad($),
      Promise.all(settings.volumes.map(path => readVolume($, path))),
    ])
    const now: MachineReading = { ...load, volumes }
    const verdict = judge(now, settings.limits)
    const before = await read($, over)
    await update($, reading, () => now)
    await update($, over, () => verdict.over)
    await update($, alert, () => verdict.alert ?? null)
    $.ui.status(verdict.status)
    const fresh = newlyOver(before, verdict.over)
    if (fresh.length > 0) $.ui.toast(`Machine: ${fresh.map(key => verdict.parts[key]).join('; ')}`)
  } finally {
    isReading = false
  }
}

export const register: Register = (on, options) => {
  const settings = readSettings(options)

  on('session.start', async ($, e, next) => {
    if (typeof settings === 'string') {
      $.ui.status(settings)
      return next(e)
    }
    await tick($, settings).catch(error => $.ui.status(failText('Machine read', error)))
    $.clock.every(settings.intervalMs, () => {
      tick($, settings).catch(error => $.ui.status(failText('Machine read', error)))
    })
    return next(e)
  })

  // Adds one line for the model only while a limit is passed; otherwise the prompt is untouched.
  on('prompt.compose', async ($, e, next) => {
    const composed = await next(e)
    const line = await read($, alert)
    if (line === null) return composed
    return {
      sections: [...composed.sections, { id: 'hylla-machine:alert', text: line, scope: 'session' as const }],
    }
  })
}
