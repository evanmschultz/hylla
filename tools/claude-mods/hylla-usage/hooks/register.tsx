import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { MachineReading, MachineVolume, UsageDetail, UsageFigures, UsageRow } from '../types'
import { bandFigures, fitBand, SEPARATOR } from './band'
import type { Loudness } from './band'
import { failText, gibText, judge, newlyOver, parseLoad, parseSpace, readSettings } from './machine'
import type { Settings } from './machine'
import {
  errorText,
  groupServers,
  levelOf,
  readLevels,
  shortToolName,
  toDetail,
  toFigures,
  tokensText,
  untilText,
} from './view'

const PANE = 'hylla-usage'
const TABS = [
  { id: 'context', label: 'Context', hotkey: '1' },
  { id: 'mcp', label: 'MCP', hotkey: '2' },
  { id: 'memory', label: 'Memory', hotkey: '3' },
  { id: 'skills', label: 'Skills', hotkey: '4' },
  { id: 'agents', label: 'Agents', hotkey: '5' },
  { id: 'commands', label: 'Commands', hotkey: '6' },
  { id: 'machine', label: 'Machine', hotkey: '7' },
] as const
/** The least time between two full breakdowns a measurement starts, so the pane never floods the token-count API. */
const DETAIL_GAP_MS = 20_000
/** Each outside call ends within this, so a stuck command never holds the band. */
const CALL_TIMEOUT_MS = 3000
/** The band's lead: it shows whether a press opens or closes the pane. */
const LEAD_CLOSED = '▸ '
const LEAD_OPEN = '▾ '

const figures = atom({ plugin: 'hylla-usage', key: 'figures' } as const, null)
const detail = atom({ plugin: 'hylla-usage', key: 'detail' } as const, null)
const calls = atom({ plugin: 'hylla-usage', key: 'calls' } as const, {})
const tab = atom({ plugin: 'hylla-usage', key: 'tab' } as const, 'context')
const server = atom({ plugin: 'hylla-usage', key: 'server' } as const, '')
const now = atom({ plugin: 'hylla-usage', key: 'now' } as const, 0)
const isOpen = atom({ plugin: 'hylla-usage', key: 'isOpen' } as const, false)
const reading = atom({ plugin: 'hylla-usage', key: 'reading' } as const, null)
const alert = atom({ plugin: 'hylla-usage', key: 'alert' } as const, null)
const over = atom({ plugin: 'hylla-usage', key: 'over' } as const, [])

const COLOURS: Record<Loudness, string | undefined> = {
  ok: undefined,
  warn: 'warning',
  critical: 'error',
  fault: 'error',
}

let lastDetailAt = 0
let isReading = false

async function refreshFigures($: EngineInterface): Promise<void> {
  let next: UsageFigures
  try {
    const usage = await $.session.usage()
    next = toFigures(usage.context, usage.rateLimits)
  } catch (error) {
    next = { limits: [], error: errorText('Usage read', error) }
  }
  await update($, figures, () => next)
}

async function refreshDetail($: EngineInterface): Promise<void> {
  lastDetailAt = await $.clock.now()
  let next: UsageDetail
  try {
    const usage = await $.session.usage({ breakdown: 'full' })
    const breakdown = usage.context.breakdown
    next =
      breakdown === undefined
        ? emptyDetail('Context breakdown: Claude Code gave none (no session bound yet).')
        : toDetail(breakdown)
  } catch (error) {
    next = emptyDetail(errorText('Context breakdown read', error))
  }
  await update($, detail, () => next)
}

function refreshDetailLater($: EngineInterface): void {
  $.clock.after(0, () => {
    refreshDetail($).catch(error => $.ui.toast(errorText('Usage detail', error)))
  })
}

async function openPane($: EngineInterface): Promise<void> {
  await $.ui.open({ id: PANE, title: 'Usage detail', focus: true, closeOnEscape: true })
  await update($, isOpen, () => true)
  refreshDetailLater($)
}

/** One press opens the pane, the next closes it; the engine's list of open panes decides which. */
async function togglePane($: EngineInterface): Promise<void> {
  const panes = await $.ui.panes()
  if (panes.some(pane => pane.id === PANE)) {
    await $.ui.close({ id: PANE })
    await update($, isOpen, () => false)
    return
  }
  await openPane($)
}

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
    const space = parseSpace(run.stdout)
    return space === undefined ? { path, error: 'read failed (df output not understood)' } : { path, ...space }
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
    const fresh: MachineReading = { ...load, volumes }
    const verdict = judge(fresh, settings.limits)
    const before = await read($, over)
    await update($, reading, () => fresh)
    await update($, over, () => verdict.over)
    await update($, alert, () => verdict.alert ?? null)
    const crossed = newlyOver(before, verdict.over)
    if (crossed.length > 0) $.ui.toast(`Machine: ${crossed.map(key => verdict.parts[key]).join('; ')}`)
  } finally {
    isReading = false
  }
}

export const register: Register = (on, options) => {
  const levels = readLevels(options)
  const settings = readSettings(options)

  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: 'usage-detail',
      description: 'Open or close the usage and machine detail pane',
    })
    await update($, now, () => 0)
    await refreshFigures($)
    $.clock.every(60_000, () => {
      $.clock
        .now()
        .then(time => update($, now, () => time))
        .catch(error => $.ui.toast(errorText('Usage clock', error)))
    })
    if (typeof settings !== 'string') {
      await tick($, settings).catch(error => $.ui.toast(failText('Machine read', error)))
      $.clock.every(settings.intervalMs, () => {
        tick($, settings).catch(error => $.ui.toast(failText('Machine read', error)))
      })
    }
    return next(e)
  })

  on('session.measure', async ($, e, next) => {
    const time = await $.clock.now()
    await update($, now, () => time)
    await update($, figures, () => toFigures(e.context, e.rateLimits))
    if (e.changed.includes('context') && time - lastDetailAt >= DETAIL_GAP_MS) {
      const panes = await $.ui.panes()
      if (panes.some(pane => pane.id === PANE)) refreshDetailLater($)
    }
    return next(e)
  })

  // Observes only: counts each MCP call, then hands it on untouched.
  on('tool.call', async ($, e, next) => {
    const name = String(e.tool)
    if (name.startsWith('mcp__')) {
      await update($, calls, counts => ({ ...counts, [name]: (counts[name] ?? 0) + 1 }))
    }
    return next(e)
  }).catch(($, e, next) => next(e))

  // Observes only: a close by the person (Esc, the close mark) turns the band's lead back.
  on('ui.close', async ($, e, next) => {
    const closed = await next(e)
    if (e.id === PANE) await update($, isOpen, () => false)
    return closed
  }).catch(($, e, next) => next(e))

  // Adds one line for the model only while a machine limit is passed; otherwise the prompt is untouched.
  on('prompt.compose', async ($, e, next) => {
    const composed = await next(e)
    const line = await read($, alert)
    if (line === null) return composed
    return {
      sections: [...composed.sections, { id: 'hylla-usage:machine-alert', text: line, scope: 'session' as const }],
    }
  })

  on('command.run', { command: 'usage-detail' }, async $ => {
    await togglePane($)
    return { text: (await read($, isOpen)) ? 'Usage detail opened.' : 'Usage detail closed.' }
  })

  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    if (e.props.hasSurvey) return next(e)
    const { Box, Text, Button } = $.ui.resolve(e)
    const problems = [levels, settings].filter((one): one is string => typeof one === 'string')
    if (problems.length > 0) {
      return (
        <Box flexDirection="column">
          {problems.map(problem => (
            <Text key={problem} color="error" wrap="wrap">
              {problem}
            </Text>
          ))}
        </Box>
      )
    }
    if (typeof levels === 'string' || typeof settings === 'string') return next(e)
    const usage = await read($, figures)
    const machine = await read($, reading)
    const time = (await read($, now)) || (await $.clock.now())
    const open = await read($, isOpen)
    const lead = open ? LEAD_OPEN : LEAD_CLOSED
    const line = fitBand(bandFigures(usage, machine, levels, settings.limits, time), e.props.bodyColumns, lead)
    return (
      <Box flexDirection="row">
        <Button
          key="band"
          plain
          autoFocus
          label={open ? 'Close usage detail' : 'Open usage detail'}
          onPress={() => togglePane($)}
        >
          {lead}
          {line.pieces.map((piece, index) => (
            <Text
              key={`fig:${piece.key}`}
              color={COLOURS[piece.loudness]}
              bold={piece.loudness === 'ok' ? undefined : true}
            >
              {index === 0 ? '' : SEPARATOR}
              {piece.text}
            </Text>
          ))}
        </Button>
      </Box>
    )
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Text, Button } = $.ui.resolve(e)
    const current = await read($, tab)
    const header = (
      <Box flexDirection="row" flexWrap="wrap">
        {TABS.map(one => (
          <Button
            key={`tab:${one.id}`}
            label={one.label}
            hotkey={one.hotkey}
            variant={one.id === current ? 'primary' : 'secondary'}
            autoFocus={one.id === current ? true : undefined}
            onPress={() => update($, tab, () => one.id)}
          />
        ))}
        <Button key="refresh" label="Refresh" hotkey="r" onPress={() => refreshDetail($)} />
        <Button key="close" label="Close" role="dismiss" onPress={() => togglePane($)} />
      </Box>
    )

    if (current === 'machine') {
      let body
      if (typeof settings === 'string') {
        body = <Text color="error">{settings}</Text>
      } else {
        const shown = await read($, reading)
        body =
          shown === null ? (
            <Text dimColor>No machine reading yet.</Text>
          ) : (
            <Box flexDirection="column">
              <Text dimColor>
                Read every {Math.round(settings.intervalMs / 1000)} s. Marked over load {settings.limits.load} or under{' '}
                {settings.limits.floorGiB} GiB free.
              </Text>
              {shown.load === undefined ? (
                <Text key="load" color="error">
                  Load: {shown.loadError ?? 'no reading'}
                </Text>
              ) : shown.load > settings.limits.load ? (
                <Text key="load" color="error" bold>
                  Load {shown.load.toFixed(1)} (high, over {settings.limits.load})
                </Text>
              ) : (
                <Text key="load">Load {shown.load.toFixed(1)}</Text>
              )}
              {shown.volumes.map(volume =>
                volume.freeGiB === undefined ? (
                  <Text key={`vol:${volume.path}`} color="error">
                    {volume.path}: {volume.error ?? 'no reading'}
                  </Text>
                ) : volume.freeGiB < settings.limits.floorGiB ? (
                  <Text key={`vol:${volume.path}`} color="error" bold>
                    {volume.path}: {gibText(volume.freeGiB)} free of {gibText(volume.totalGiB ?? 0)} (low, under{' '}
                    {settings.limits.floorGiB} GiB)
                  </Text>
                ) : (
                  <Text key={`vol:${volume.path}`}>
                    {volume.path}: {gibText(volume.freeGiB)} free of {gibText(volume.totalGiB ?? 0)}
                  </Text>
                ),
              )}
            </Box>
          )
      }
      return (
        <Box flexDirection="column">
          {header}
          {body}
        </Box>
      )
    }

    const shown = await read($, detail)
    if (shown === null) {
      return (
        <Box flexDirection="column">
          {header}
          <Text dimColor>Reading the context breakdown...</Text>
        </Box>
      )
    }
    if (shown.error !== undefined) {
      return (
        <Box flexDirection="column">
          {header}
          <Text color="error">{shown.error}</Text>
        </Box>
      )
    }

    const rows = (list: UsageRow[], empty: string) =>
      list.length === 0 ? (
        <Text dimColor>{empty}</Text>
      ) : (
        <Box flexDirection="column">
          {[...list]
            .sort((a, b) => b.tokens - a.tokens)
            .map((row, index) => (
              <Box key={`row:${index}`} flexDirection="row">
                <Box width={9}>
                  <Text>{tokensText(row.tokens)}</Text>
                </Box>
                <Text wrap="truncate-middle">{row.name}</Text>
                {row.note === undefined ? null : <Text dimColor> {row.note}</Text>}
              </Box>
            ))}
        </Box>
      )

    let body
    if (current === 'mcp') {
      const counts = await read($, calls)
      const open = await read($, server)
      const servers = groupServers(shown.mcpTools, counts)
      body =
        servers.length === 0 ? (
          <Text dimColor>No MCP tools in this session.</Text>
        ) : (
          <Box flexDirection="column">
            <Text dimColor>Tokens are the tool schemas. Calls are counted since this mod loaded.</Text>
            {servers.map(one => (
              <Box key={`srv:${one.name}`} flexDirection="column">
                <Button
                  key={`server:${one.name}`}
                  plain
                  onPress={() => update($, server, was => (was === one.name ? '' : one.name))}
                >
                  {open === one.name ? 'v ' : '> '}
                  {one.name}
                  <Text dimColor>
                    {'  '}
                    {tokensText(one.tokens)} tokens · {one.tools.length} tools · {one.calls} calls
                  </Text>
                </Button>
                {open !== one.name
                  ? null
                  : one.tools.map(tool => (
                      <Box key={`tool:${tool.name}`} flexDirection="row">
                        <Text>{'    '}</Text>
                        <Box width={9}>
                          <Text>{tokensText(tool.tokens)}</Text>
                        </Box>
                        <Text wrap="truncate">{shortToolName(tool.name, one.name)}</Text>
                        <Text dimColor>
                          {'  '}
                          {tool.calls} calls{tool.isLoaded ? '' : ' · not loaded'}
                        </Text>
                      </Box>
                    ))}
              </Box>
            ))}
          </Box>
        )
    } else if (current === 'memory') {
      body = rows(shown.memory, 'No memory files in the context.')
    } else if (current === 'skills') {
      body = (
        <Box flexDirection="column">
          {shown.skillsTotal === undefined ? null : (
            <Text dimColor>
              {tokensText(shown.skillsTotal.tokens)} tokens · {shown.skillsTotal.included} of{' '}
              {shown.skillsTotal.total} skills listed
            </Text>
          )}
          {rows(shown.skills, 'No skills listed.')}
        </Box>
      )
    } else if (current === 'agents') {
      body = rows(shown.agents, 'No custom agents listed.')
    } else if (current === 'commands') {
      body =
        shown.commands === undefined ? (
          <Text dimColor>No slash commands listed.</Text>
        ) : (
          <Box flexDirection="column">
            <Text>
              {tokensText(shown.commands.tokens)} tokens · {shown.commands.included} of {shown.commands.total}{' '}
              commands listed
            </Text>
            <Text dimColor>Claude Code gives one total for commands, not one per command.</Text>
          </Box>
        )
    } else {
      const usage = await read($, figures)
      const time = (await read($, now)) || (await $.clock.now())
      const windows = (usage?.limits ?? []).filter(limit => limit.kind === 'five_hour' || limit.kind === 'seven_day')
      body = (
        <Box flexDirection="column">
          {usage?.error === undefined ? null : <Text color="error">{usage.error}</Text>}
          {typeof levels === 'string' ? null : windows.length === 0 ? (
            <Text dimColor>No rate limits reported (Claude Code reports them on a subscription only).</Text>
          ) : (
            windows.map(limit => {
              const level = levelOf(limit.percentUsed, levels)
              const until = untilText(limit.resetsAt, time)
              return (
                <Text key={`limit:${limit.kind}`} color={COLOURS[level]} bold={level === 'ok' ? undefined : true}>
                  {limit.kind === 'five_hour' ? '5-hour' : 'Weekly'} limit {Math.round(limit.percentUsed)}%
                  {level === 'ok' ? '' : level === 'critical' ? ' (very high)' : ' (high)'}
                  {until === undefined ? '' : `, resets in ${until}`}
                </Text>
              )
            })
          )}
          {rows(shown.categories, 'No categories.')}
        </Box>
      )
    }

    return (
      <Box flexDirection="column">
        {header}
        <Text bold>
          {tokensText(shown.totalTokens)} of {tokensText(shown.maxTokens)} tokens ({Math.round(shown.percent)}%) ·{' '}
          {shown.model}
        </Text>
        {body}
      </Box>
    )
  })
}

function emptyDetail(error: string): UsageDetail {
  return {
    model: '',
    totalTokens: 0,
    maxTokens: 0,
    percent: 0,
    categories: [],
    mcpTools: [],
    memory: [],
    skills: [],
    agents: [],
    error,
  }
}
