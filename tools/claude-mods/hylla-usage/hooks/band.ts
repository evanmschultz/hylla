import type { MachineReading, UsageFigures } from '../types'
import type { Limits } from './machine'
import { levelOf, untilText } from './view'
import type { Levels } from './view'

/** How loud a figure is; `fault` is a failed read, never a passed level. */
export type Loudness = 'ok' | 'warn' | 'critical' | 'fault'

/**
 * One figure of the band. `rank` orders what is dropped on a narrow band:
 * the highest rank goes first, and a figure past a level outlasts every calm one.
 */
export type Figure = {
  key: string
  label: string
  value: string
  loudness: Loudness
  /** The word said past a level, as `(high)`; the short form is `!`. */
  word: string
  reset?: string
  rank: number
}

/** One drawn piece of the band. */
export type BandPiece = { key: string; text: string; loudness: Loudness }

/** The band as it fits: its pieces, and how far it was shortened (0 is full). */
export type BandLine = { pieces: BandPiece[]; stage: number; dropped: string[] }

export const SEPARATOR = ' · '

function percentValue(percent: number): string {
  return `${Math.round(percent)}%`
}

function percentWord(loudness: Loudness): string {
  return loudness === 'critical' ? 'very high' : 'high'
}

/** A volume's name in the band: none for `/`, else its last path part. */
export function volumeLabel(path: string): string {
  if (path === '/') return ''
  const parts = path.split('/').filter(part => part.length > 0)
  return parts[parts.length - 1] ?? path
}

/** Free space in the band's short form: `235G`, `8.4G`. */
export function shortGib(value: number): string {
  return value >= 10 ? `${Math.round(value)}G` : `${value.toFixed(1)}G`
}

/** Every figure the band can show, from the usage figures and the machine reading. */
export function bandFigures(
  usage: UsageFigures | null,
  machine: MachineReading | null,
  levels: Levels,
  limits: Limits | undefined,
  now: number,
): Figure[] {
  const figures: Figure[] = []
  if (usage === null || usage.error !== undefined || usage.contextPercent === undefined) {
    const loudness: Loudness = usage?.error === undefined ? 'ok' : 'fault'
    figures.push({ key: 'ctx', label: 'ctx', value: loudness === 'fault' ? '?' : '--', loudness, word: '', rank: 0 })
  } else {
    const loudness = levelOf(usage.contextPercent, levels)
    figures.push({
      key: 'ctx',
      label: 'ctx',
      value: percentValue(usage.contextPercent),
      loudness,
      word: percentWord(loudness),
      rank: 0,
    })
  }
  const windows: [string, string, number][] = [
    ['five_hour', '5h', 1],
    ['seven_day', 'wk', 4],
  ]
  for (const [kind, label, rank] of windows) {
    const limit = usage?.limits.find(one => one.kind === kind)
    if (limit === undefined) continue
    const loudness = levelOf(limit.percentUsed, levels)
    figures.push({
      key: label,
      label,
      value: percentValue(limit.percentUsed),
      loudness,
      word: percentWord(loudness),
      reset: untilText(limit.resetsAt, now),
      rank,
    })
  }
  if (machine !== null) {
    if (machine.load === undefined) {
      figures.push({ key: 'load', label: 'load', value: '?', loudness: 'fault', word: '', rank: 3 })
    } else {
      const isOver = limits !== undefined && machine.load > limits.load
      figures.push({
        key: 'load',
        label: 'load',
        value: machine.load.toFixed(1),
        loudness: isOver ? 'critical' : 'ok',
        word: 'high',
        rank: 3,
      })
    }
    machine.volumes.forEach((volume, index) => {
      const rank = index === 0 ? 2 : 5 + index
      const label = volumeLabel(volume.path)
      if (volume.freeGiB === undefined) {
        figures.push({ key: `vol:${volume.path}`, label, value: '?', loudness: 'fault', word: '', rank })
        return
      }
      const isLow = limits !== undefined && volume.freeGiB < limits.floorGiB
      figures.push({
        key: `vol:${volume.path}`,
        label,
        value: shortGib(volume.freeGiB),
        loudness: isLow ? 'critical' : 'ok',
        word: 'low',
        rank,
      })
    })
  }
  return figures
}

const isLoud = (figure: Figure): boolean => figure.loudness === 'warn' || figure.loudness === 'critical'

/**
 * One figure's words at a stage: 0 full, 1 without reset times, 2 with the
 * short `!` mark, 3 without labels. A mark shows only past a level.
 */
export function figureText(figure: Figure, stage: number): string {
  const label = stage < 3 && figure.label !== '' ? `${figure.label} ` : ''
  const mark = !isLoud(figure) ? '' : stage < 2 ? ` (${figure.word})` : '!'
  const reset = stage === 0 && figure.reset !== undefined ? `, resets ${figure.reset}` : ''
  return `${label}${figure.value}${mark}${reset}`
}

/** The cells a line of pieces takes, the lead included. */
export function lineWidth(pieces: readonly BandPiece[], lead: string): number {
  const text = pieces.reduce((sum, piece) => sum + piece.text.length, 0)
  return lead.length + text + SEPARATOR.length * Math.max(0, pieces.length - 1)
}

function piecesAt(figures: readonly Figure[], stage: number): BandPiece[] {
  return figures.map(figure => ({ key: figure.key, text: figureText(figure, stage), loudness: figure.loudness }))
}

/**
 * Fits the band in `columns`: drop reset times, then the long marks, then
 * labels, then whole figures, calm ones before marked ones, highest rank first.
 * Never cuts inside a word; the first figure always stays.
 */
export function fitBand(figures: readonly Figure[], columns: number, lead: string): BandLine {
  for (let stage = 0; stage <= 3; stage += 1) {
    const pieces = piecesAt(figures, stage)
    if (lineWidth(pieces, lead) <= columns) return { pieces, stage, dropped: [] }
  }
  const order = [...figures]
    .filter(figure => figure.rank !== 0)
    .sort((a, b) => Number(isLoud(a)) - Number(isLoud(b)) || b.rank - a.rank)
  const kept = [...figures]
  const dropped: string[] = []
  for (const figure of order) {
    kept.splice(kept.indexOf(figure), 1)
    dropped.push(figure.key)
    const pieces = piecesAt(kept, 3)
    if (lineWidth(pieces, lead) <= columns) return { pieces, stage: 4, dropped }
  }
  return { pieces: piecesAt(kept, 3), stage: 4, dropped }
}
