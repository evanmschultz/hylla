import type { MachineReading } from '../types'

export type Limits = { load: number; floorGiB: number }

export type Settings = { intervalMs: number; volumes: string[]; limits: Limits }

/** What one reading means: which limits are passed, the words for each, and the model's line. */
export type Verdict = { over: string[]; alert: string | undefined; parts: Record<string, string> }

/** Reads the machine options; a value that cannot be used is a plain error, never a guess. */
export function readSettings(options: Readonly<Record<string, unknown>>): Settings | string {
  const seconds = Number(options.interval_seconds ?? 5)
  const load = Number(options.load_alert ?? 36)
  const floorGiB = Number(options.free_floor_gib ?? 20)
  const volumes = String(options.volumes ?? '/')
    .split(',')
    .map(one => one.trim())
    .filter(one => one.length > 0)
  if (!Number.isFinite(seconds) || seconds < 1) return 'Machine: the refresh time must be 1 second or more.'
  if (!Number.isFinite(load) || load < 0) return 'Machine: the load alert level must be 0 or more.'
  if (!Number.isFinite(floorGiB) || floorGiB < 0) return 'Machine: the free space floor must be 0 or more.'
  if (volumes.length === 0) return 'Machine: list at least one volume, such as /.'
  return { intervalMs: Math.round(seconds * 1000), volumes, limits: { load, floorGiB } }
}

/**
 * The 1-minute load from `sysctl -n vm.loadavg` (`{ 1.23 1.45 1.67 }`) or
 * from `uptime` (`load averages: 1.23 1.45 1.67`, or with commas on Linux).
 */
export function parseLoad(text: string): number | undefined {
  const match = /\{\s*([\d.]+)/.exec(text) ?? /load averages?:\s*([\d.]+)/.exec(text)
  if (match === null) return undefined
  const value = Number(match[1])
  return Number.isFinite(value) ? value : undefined
}

/**
 * Free and total space in GiB from `df -k -P <path>`. The fields are read
 * leftward from the `NN%` capacity field (available, used, total 1024-byte
 * blocks), so a device name with spaces does not shift them.
 */
export function parseSpace(text: string): { freeGiB: number; totalGiB: number } | undefined {
  const lines = text.trim().split('\n')
  const last = lines[lines.length - 1]
  if (last === undefined || lines.length < 2) return undefined
  const fields = last.trim().split(/\s+/)
  const capacity = fields.findIndex(field => /^\d+%$/.test(field))
  if (capacity < 3) return undefined
  const free = Number(fields[capacity - 1])
  const total = Number(fields[capacity - 3])
  if (!Number.isFinite(free) || !Number.isFinite(total)) return undefined
  return { freeGiB: free / (1024 * 1024), totalGiB: total / (1024 * 1024) }
}

/** GiB in short words: `235 GiB`, `12.3 GiB`. */
export function gibText(value: number): string {
  return value >= 100 ? `${Math.round(value)} GiB` : `${value.toFixed(1)} GiB`
}

/** Judges one reading against the limits; a failed read is never a passed limit. */
export function judge(reading: MachineReading, limits: Limits): Verdict {
  const over: string[] = []
  const parts: Record<string, string> = {}
  if (reading.load !== undefined && reading.load > limits.load) {
    over.push('load')
    parts.load = `load ${reading.load.toFixed(1)} is over ${limits.load}`
  }
  for (const volume of reading.volumes) {
    if (volume.freeGiB !== undefined && volume.freeGiB < limits.floorGiB) {
      const key = `volume:${volume.path}`
      over.push(key)
      parts[key] = `${volume.path} has ${gibText(volume.freeGiB)} free, under ${limits.floorGiB} GiB`
    }
  }
  const alert =
    over.length === 0 ? undefined : `Machine under strain: ${over.map(key => parts[key]).join('; ')}.`
  return { over, alert, parts }
}

/** The limits passed in this reading that were not passed in the last one. */
export function newlyOver(before: readonly string[], now: readonly string[]): string[] {
  return now.filter(key => !before.includes(key))
}

/** Why a read failed, in plain words. */
export function failText(what: string, error: unknown): string {
  const reason = error instanceof Error ? error.message : String(error)
  return `${what} failed (${reason.trim().split('\n')[0]?.slice(0, 120) ?? ''})`
}
