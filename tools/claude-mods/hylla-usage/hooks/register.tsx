import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { UsageDetail, UsageFigures, UsageRow } from '../types'
import {
  bandParts,
  errorText,
  groupServers,
  readLevels,
  shortToolName,
  toDetail,
  toFigures,
  tokensText,
} from './view'
import type { Level } from './view'

const PANE = 'hylla-usage'
const TABS = [
  { id: 'context', label: 'Context', hotkey: '1' },
  { id: 'mcp', label: 'MCP', hotkey: '2' },
  { id: 'memory', label: 'Memory', hotkey: '3' },
  { id: 'skills', label: 'Skills', hotkey: '4' },
  { id: 'agents', label: 'Agents', hotkey: '5' },
  { id: 'commands', label: 'Commands', hotkey: '6' },
] as const
/** The least time between two full breakdowns a measurement starts, so the pane never floods the token-count API. */
const DETAIL_GAP_MS = 20_000

const figures = atom({ plugin: 'hylla-usage', key: 'figures' } as const, null)
const detail = atom({ plugin: 'hylla-usage', key: 'detail' } as const, null)
const calls = atom({ plugin: 'hylla-usage', key: 'calls' } as const, {})
const tab = atom({ plugin: 'hylla-usage', key: 'tab' } as const, 'context')
const server = atom({ plugin: 'hylla-usage', key: 'server' } as const, '')
const now = atom({ plugin: 'hylla-usage', key: 'now' } as const, 0)

const COLOURS: Record<Level, string | undefined> = { ok: undefined, warn: 'warning', critical: 'error' }

let lastDetailAt = 0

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
  refreshDetailLater($)
}

export const register: Register = (on, options) => {
  const levels = readLevels(options)

  on('session.start', async ($, e, next) => {
    await $.command.register({ name: 'usage-detail', description: 'Show what fills the context, MCP tool calls included' })
    await update($, now, () => 0)
    await refreshFigures($)
    $.clock.every(60_000, () => {
      $.clock
        .now()
        .then(time => update($, now, () => time))
        .catch(error => $.ui.toast(errorText('Usage clock', error)))
    })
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

  on('command.run', { command: 'usage-detail' }, async $ => {
    await openPane($)
    return { text: 'Usage detail opened.' }
  })

  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    if (e.props.hasSurvey) return next(e)
    const { Box, Text, Button } = $.ui.resolve(e)
    if (typeof levels === 'string') {
      return (
        <Box flexDirection="row">
          <Text color="error" wrap="truncate">
            {levels}
          </Text>
        </Box>
      )
    }
    const shown = await read($, figures)
    if (shown === null) {
      return (
        <Box flexDirection="row">
          <Text dimColor wrap="truncate">
            Usage: no reading yet
          </Text>
        </Box>
      )
    }
    if (shown.error !== undefined) {
      return (
        <Box flexDirection="row">
          <Text color="error" wrap="truncate">
            {shown.error}
          </Text>
        </Box>
      )
    }
    const time = (await read($, now)) || (await $.clock.now())
    const parts = bandParts(shown, levels, time)
    return (
      <Box flexDirection="row">
        {parts.map((part, index) => (
          <Text key={part.key} color={COLOURS[part.level]} bold={part.level !== 'ok'} wrap="truncate">
            {index === 0 ? '' : '  ·  '}
            {part.text}
          </Text>
        ))}
        <Text> </Text>
        <Button key="details" label="Details" hotkey="d" dimColor onPress={() => openPane($)} />
      </Box>
    )
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Text, Button } = $.ui.resolve(e)
    const current = await read($, tab)
    const shown = await read($, detail)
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
        <Button key="close" label="Close" role="dismiss" onPress={() => $.ui.close({ id: PANE })} />
      </Box>
    )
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
      body = rows(shown.categories, 'No categories.')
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
