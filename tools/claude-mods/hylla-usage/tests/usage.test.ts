import { describe, expect, mock, test } from 'claude-code/testing'
import type { SessionContextBreakdown, SessionUsage } from 'claude-code'

import { bandParts, groupServers, readLevels, untilText } from '../hooks/view'

const NOW = Date.parse('2026-10-10T12:00:00Z')
const SURFACES = ['terminal', 'desktop'] as const

const BAND = {
  component: 'AbovePrompt',
  props: {
    hasSurvey: false,
    isWorking: false,
    maxRows: 6,
    bodyColumns: 140,
    scroll: { offset: 0, bodyRows: 6 },
    view: {},
  },
} as const

const PANE = {
  component: 'Pane',
  requestId: 'hylla-usage',
  props: {
    title: 'Usage detail',
    isFocused: true,
    bodyColumns: 100,
    placement: 'dock',
    scroll: { offset: 0, bodyRows: 40 },
    view: {},
  },
} as const

const LIMITS = [
  { kind: 'five_hour', percentUsed: 31, resetsAt: '2026-10-10T14:10:00Z' },
  { kind: 'seven_day', percentUsed: 92.5, resetsAt: '2026-10-13T16:00:00Z' },
]

const BREAKDOWN: SessionContextBreakdown = {
  categories: [
    { name: 'System prompt', tokens: 3000, color: 'promptBorder', isDeferred: false, kind: 'used' },
    { name: 'MCP tools', tokens: 9000, color: 'permission', isDeferred: false, kind: 'used' },
    { name: 'Free space', tokens: 150000, color: 'inactive', isDeferred: false, kind: 'free' },
  ],
  totalTokens: 50000,
  maxTokens: 200000,
  rawMaxTokens: 200000,
  autocompactSource: 'auto',
  percentage: 25,
  gridRows: [],
  model: 'test-model',
  memoryFiles: [{ path: '/repo/CLAUDE.md', type: 'Project', tokens: 2100 }],
  mcpTools: [
    { name: 'mcp__linear__create_issue', serverName: 'linear', tokens: 700, isLoaded: true },
    { name: 'mcp__linear__list_issues', serverName: 'linear', tokens: 500, isLoaded: false },
    { name: 'mcp__graphify__query_graph', serverName: 'graphify', tokens: 2000, isLoaded: true },
  ],
  agents: [{ agentType: 'reviewer', source: 'projectSettings', tokens: 80 }],
  slashCommands: { totalCommands: 40, includedCommands: 38, tokens: 1500 },
  skills: {
    totalSkills: 2,
    includedSkills: 2,
    tokens: 400,
    skillFrontmatter: [{ name: 'graphify', source: 'userSettings', tokens: 250 }],
  },
  isAutoCompactEnabled: true,
  apiUsage: null,
}

describe('pure view', () => {
  test('levels: warn below critical, else a plain error', () => {
    expect(readLevels({ warn_percent: 70, critical_percent: 90 })).toEqual({ warn: 70, critical: 90 })
    expect(readLevels({ warn_percent: 95, critical_percent: 90 })).toMatch(/must be below/)
  })

  test('reset times read in short words', () => {
    expect(untilText('2026-10-10T12:12:00Z', NOW)).toBe('12m')
    expect(untilText('2026-10-10T14:10:00Z', NOW)).toBe('2h 10m')
    expect(untilText('2026-10-13T16:00:00Z', NOW)).toBe('3d 4h')
    expect(untilText(undefined, NOW)).toBeUndefined()
  })

  test('band parts carry words for each level, not colour alone', () => {
    const parts = bandParts({ contextPercent: 75, limits: LIMITS }, { warn: 70, critical: 90 }, NOW)
    expect(parts.map(part => part.text)).toEqual([
      'Context 75% (high)',
      '5h 31%, resets in 2h 10m',
      'Week 93% (very high), resets in 3d 4h',
    ])
    expect(parts.map(part => part.level)).toEqual(['warn', 'ok', 'critical'])
  })

  test('no limits reported says so', () => {
    const parts = bandParts({ contextPercent: 10, limits: [] }, { warn: 70, critical: 90 }, NOW)
    expect(parts.map(part => part.text)).toEqual(['Context 10%', 'Limits: none reported'])
  })

  test('MCP tools group by server, biggest first, with call counts', () => {
    const servers = groupServers(
      BREAKDOWN.mcpTools,
      { 'mcp__linear__create_issue': 3, 'mcp__graphify__query_graph': 1 },
    )
    expect(servers.map(one => [one.name, one.tokens, one.calls, one.tools.length])).toEqual([
      ['graphify', 2000, 1, 1],
      ['linear', 1200, 3, 2],
    ])
    expect(servers[1]?.tools.map(tool => [tool.name, tool.calls])).toEqual([
      ['mcp__linear__create_issue', 3],
      ['mcp__linear__list_issues', 0],
    ])
  })
})

describe('band', () => {
  test('draws the figures a measurement carries, on each surface', async ($, on) => {
    mock.clock(on, { now: NOW })
    on('session.measure', ($, e) => ({ changed: e.changed }))
    on('ui.panes', () => ({ value: [] }))
    await $.session.measure({
      context: { tokens: 150000, window: 200000, percent: 75 },
      rateLimits: LIMITS,
      changed: ['context', 'rateLimits'],
    })
    for (const surface of SURFACES) {
      const ui = await $.ui.mount({ plugin: 'hylla-usage', surface, ...BAND })
      const context = await ui.find({ type: 'Text', text: /Context/ })
      expect(context?.text).toBe('Context 75% (high)')
      expect(context?.props.color).toBe('warning')
      const hours = await ui.find({ type: 'Text', text: /5h/ })
      expect(hours?.text).toBe('  ·  5h 31%, resets in 2h 10m')
      expect(hours?.props.color).toBeUndefined()
      const week = await ui.find({ type: 'Text', text: /Week/ })
      expect(week?.text).toBe('  ·  Week 93% (very high), resets in 3d 4h')
      expect(week?.props.color).toBe('error')
      expect(await ui.find({ type: 'Button', key: 'details' })).toBeDefined()
      await ui.unmount()
    }
  })

  test('declared levels move the colours', { options: { warn_percent: 20, critical_percent: 30 } }, async ($, on) => {
    mock.clock(on, { now: NOW })
    on('session.measure', ($, e) => ({ changed: e.changed }))
    on('ui.panes', () => ({ value: [] }))
    await $.session.measure({ context: { tokens: 50, window: 200, percent: 25 }, rateLimits: [], changed: ['context'] })
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...BAND })
    expect((await ui.find({ type: 'Text', text: /Context 25% \(high\)/ }))?.props.color).toBe('warning')
    expect(await ui.find({ type: 'Text', text: /Limits: none reported/ })).toBeDefined()
  })

  test('a failed read shows a plain line, never nothing', async ($, on) => {
    mock.clock(on, { now: NOW })
    on('command.register', ($, e) => ({ value: { command: e.name } }))
    on('session.start', ($, e) => ({ cwd: e.cwd }))
    on('session.usage', () => ({ deny: 'no usage here' }))
    await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...BAND })
    expect(await ui.find({ type: 'Text', text: /Usage read failed: .*no usage here/ })).toBeDefined()
  })

  test('a bad pair of levels is said in the band', { options: { warn_percent: 95, critical_percent: 90 } }, async $ => {
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...BAND })
    expect(await ui.find({ type: 'Text', text: /warn level \(95\) must be below critical level \(90\)/ })).toBeDefined()
  })
})

describe('pane', () => {
  test('counts MCP calls and drills into a server', async ($, on) => {
    mock.clock(on, { now: NOW })
    const usage: SessionUsage = {
      startedAt: NOW,
      context: { tokens: 50000, window: 200000, percent: 25, breakdown: BREAKDOWN },
      rateLimits: [],
    }
    on('session.usage', () => ({ value: usage }))
    on('tool.call', () => ({ result: 'ok', text: 'ok' }))
    await $.tool.call({ tool: 'mcp__linear__create_issue', title: 'a' })
    await $.tool.call({ tool: 'mcp__linear__create_issue', title: 'b' })
    await $.tool.call({ tool: 'mcp__graphify__query_graph', question: 'c' })

    for (const surface of SURFACES) {
      const ui = await $.ui.mount({ plugin: 'hylla-usage', surface, ...PANE })
      await ui.press({ key: 'refresh' })
      expect(await ui.find({ type: 'Text', text: /50\.0k of 200\.0k tokens \(25%\)/ })).toBeDefined()
      expect(await ui.find({ type: 'Text', text: 'System prompt' })).toBeDefined()

      await ui.press({ key: 'tab:mcp' })
      const linear = await ui.find({ key: 'server:linear' })
      expect(linear?.text).toContain('1.2k tokens · 2 tools · 2 calls')
      expect((await ui.find({ key: 'server:graphify' }))?.text).toContain('1 calls')
      expect(await ui.find({ type: 'Text', text: 'create_issue' })).toBeUndefined()

      await ui.press({ key: 'server:linear' })
      expect(await ui.find({ type: 'Text', text: 'create_issue' })).toBeDefined()
      expect(await ui.find({ type: 'Text', text: /2 calls$/ })).toBeDefined()
      expect(await ui.find({ type: 'Text', text: /0 calls · not loaded/ })).toBeDefined()
      await ui.press({ key: 'server:linear' })

      await ui.press({ key: 'tab:memory' })
      expect(await ui.find({ type: 'Text', text: '/repo/CLAUDE.md' })).toBeDefined()
      await ui.press({ key: 'tab:skills' })
      expect(await ui.find({ type: 'Text', text: /2 of 2 skills listed/ })).toBeDefined()
      await ui.press({ key: 'tab:agents' })
      expect(await ui.find({ type: 'Text', text: 'reviewer' })).toBeDefined()
      await ui.press({ key: 'tab:commands' })
      expect(await ui.find({ type: 'Text', text: /38 of 40/ })).toBeDefined()
      await ui.press({ key: 'tab:context' })
      await ui.unmount()
    }
  })

  test('a failed breakdown says why', async ($, on) => {
    mock.clock(on, { now: NOW })
    on('session.usage', () => ({ deny: 'token count down' }))
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...PANE })
    await ui.press({ key: 'refresh' })
    expect(await ui.find({ type: 'Text', text: /Context breakdown read failed: .*token count down/ })).toBeDefined()
  })
})
