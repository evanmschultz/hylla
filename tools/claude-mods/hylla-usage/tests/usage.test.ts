import { describe, expect, mock, test } from 'claude-code/testing'
import type { Engine } from 'claude-code/testing'
import type { On, SessionContextBreakdown, SessionRateLimit, SessionUsage } from 'claude-code'

import { groupServers, readLevels, untilText } from '../hooks/view'

const NOW = Date.parse('2026-10-10T12:00:00Z')
const SURFACES = ['terminal', 'desktop'] as const
const KIB_PER_GIB = 1024 * 1024

function band(bodyColumns: number) {
  return {
    component: 'AbovePrompt',
    props: {
      hasSurvey: false,
      isWorking: false,
      maxRows: 6,
      bodyColumns,
      scroll: { offset: 0, bodyRows: 6 },
      view: {},
    },
  } as const
}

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

const CALM_LIMITS: SessionRateLimit[] = [
  { kind: 'five_hour', percentUsed: 8, resetsAt: '2026-10-10T14:10:00Z' },
  { kind: 'seven_day', percentUsed: 56, resetsAt: '2026-10-13T16:00:00Z' },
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

/** What the machine and the session hold; a test changes it between reads. */
type World = {
  load: string
  freeKiB: number
  totalKiB: number
  missing: string[]
  percent: number
  limits: SessionRateLimit[]
  usageDenied?: string
}

function calmWorld(): World {
  return {
    load: '{ 6.70 5.00 4.00 }',
    freeKiB: 235 * KIB_PER_GIB,
    totalKiB: 926 * KIB_PER_GIB,
    missing: [],
    percent: 43,
    limits: CALM_LIMITS,
  }
}

function run(exitCode: number, stdout: string, stderr = '') {
  return { exitCode, stdout, stderr, isStdoutTruncated: false, isStderrTruncated: false }
}

/** Answers everything beneath the mod and records what it shows. */
function engineWorld(on: On, world: World) {
  const statuses: (string | undefined)[] = []
  const toasts: string[] = []
  const argvs: string[][] = []
  const panes = new Set<string>()
  const opens: { focus?: true; closeOnEscape?: true }[] = []
  on('process.run', ($, e) => {
    argvs.push([...e.argv])
    expect(e.init?.timeoutMs, 'every outside call has a timeout').toBeGreaterThan(0)
    if (e.argv[0] === 'sysctl') return { value: run(0, world.load) }
    if (e.argv[0] === 'df') {
      const path = e.argv[e.argv.length - 1] ?? ''
      if (world.missing.includes(path)) return { value: run(1, '', `df: ${path}: No such file or directory\n`) }
      const used = world.totalKiB - world.freeKiB
      return {
        value: run(
          0,
          `Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/x ${world.totalKiB} ${used} ${world.freeKiB} 6% ${path}\n`,
        ),
      }
    }
    return { deny: `unexpected command ${e.argv.join(' ')}` }
  })
  on('session.usage', () => {
    if (world.usageDenied !== undefined) return { deny: world.usageDenied }
    const usage: SessionUsage = {
      startedAt: NOW,
      context: { tokens: world.percent * 2000, window: 200000, percent: world.percent, breakdown: BREAKDOWN },
      rateLimits: world.limits,
    }
    return { value: usage }
  })
  on('command.register', ($, e) => ({ value: { command: e.name } }))
  on('session.start', ($, e) => ({ cwd: e.cwd }))
  on('session.measure', ($, e) => ({ changed: e.changed }))
  on('ui.status', ($, e) => {
    statuses.push(e.text)
    return { value: undefined }
  })
  on('ui.toast', ($, e) => {
    toasts.push(e.text)
    return { value: undefined }
  })
  on('ui.open', ($, e) => {
    panes.add(e.id)
    opens.push({ focus: e.focus, closeOnEscape: e.closeOnEscape })
    return { value: { isPlaced: true as const } }
  })
  on('ui.close', ($, e) => {
    panes.delete(e.id)
    return { value: undefined }
  })
  on('ui.panes', () => ({
    value: [...panes].map(id => ({ id, title: id, isShown: true, isFocused: false, isPlaced: true })),
  }))
  on('prompt.compose', () => ({ sections: [{ id: 'intro', text: 'You are Claude Code.', scope: 'shared' as const }] }))
  return { statuses, toasts, argvs, panes, opens }
}

async function start($: Engine) {
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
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

type Found = { text: string; props: Record<string, unknown>; children: unknown[] }
type Readable = {
  find: (query: { type?: string; key?: string }) => Promise<Found | undefined>
  findAll: (query: { type?: string }) => Promise<readonly Found[]>
}

/** The band's whole line as the person reads it, and each figure's colour. */
async function readBand(ui: Readable) {
  const button = await ui.find({ type: 'Button', key: 'band' })
  expect(button, 'the band is one Button').toBeDefined()
  const texts = await ui.findAll({ type: 'Text' })
  const lead = String(button?.children.find(child => typeof child === 'string') ?? '')
  return {
    label: String(button?.props.label ?? ''),
    line: lead + texts.map(text => text.text).join(''),
    colours: texts.map(text => text.props.color),
  }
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

  test('MCP tools group by server, biggest first, with call counts', () => {
    const servers = groupServers(BREAKDOWN.mcpTools, { 'mcp__linear__create_issue': 3, 'mcp__graphify__query_graph': 1 })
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
  test('one line that shortens by width, whole words only', async ($, on) => {
    mock.clock(on, { now: NOW })
    engineWorld(on, calmWorld())
    await start($)
    const expected: [number, string][] = [
      [140, '▸ ctx 43% · 5h 8%, resets 2h 10m · wk 56%, resets 3d 4h · load 6.7 · 235G'],
      [60, '▸ ctx 43% · 5h 8% · wk 56% · load 6.7 · 235G'],
      [40, '▸ 43% · 8% · 56% · 6.7 · 235G'],
      [20, '▸ 43% · 8% · 235G'],
      [8, '▸ 43%'],
    ]
    for (const surface of SURFACES) {
      for (const [columns, line] of expected) {
        const ui = await $.ui.mount({ plugin: 'hylla-usage', surface, ...band(columns) })
        const shown = await readBand(ui)
        expect(shown.line, `${columns} columns on ${surface}`).toBe(line)
        expect(shown.line.length, `${columns} columns fit`).toBeLessThanOrEqual(Math.max(columns, 5))
        await ui.unmount()
      }
    }
  })

  test('no colour, mark or warning sign below the levels, and no status line ever', async ($, on) => {
    mock.clock(on, { now: NOW })
    const seen = engineWorld(on, calmWorld())
    await start($)
    for (const columns of [140, 40]) {
      const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(columns) })
      const shown = await readBand(ui)
      expect(shown.colours.every(colour => colour === undefined), 'no colour below the levels').toBe(true)
      expect(shown.line).not.toMatch(/[!⚠]|\(high\)|\(low\)/)
      await ui.unmount()
    }
    expect(seen.statuses, 'the status line under the prompt is never used').toEqual([])
  })

  test('past a level: colour plus words, and a short mark when narrow', async ($, on) => {
    mock.clock(on, { now: NOW })
    const world = calmWorld()
    world.percent = 75
    world.limits = [
      { kind: 'five_hour', percentUsed: 8, resetsAt: '2026-10-10T14:10:00Z' },
      { kind: 'seven_day', percentUsed: 92.5, resetsAt: '2026-10-13T16:00:00Z' },
    ]
    world.load = '{ 40.00 30.00 20.00 }'
    world.freeKiB = 12 * KIB_PER_GIB
    engineWorld(on, world)
    await start($)

    const wide = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(200) })
    const full = await readBand(wide)
    expect(full.line).toBe(
      '▸ ctx 75% (high) · 5h 8%, resets 2h 10m · wk 93% (very high), resets 3d 4h · load 40.0 (high) · 12G (low)',
    )
    expect(full.colours).toEqual(['warning', undefined, 'error', 'error', 'error'])
    await wide.unmount()

    const narrow = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(40) })
    expect((await readBand(narrow)).line).toBe('▸ 75%! · 8% · 93%! · 40.0! · 12G!')
    await narrow.unmount()

    const tiny = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(28) })
    expect((await readBand(tiny)).line, 'calm figures go before marked ones').toBe('▸ 75%! · 93%! · 40.0! · 12G!')
  })

  test('a failed read shows a question mark in the error colour, never nothing', async ($, on) => {
    mock.clock(on, { now: NOW })
    const world = calmWorld()
    world.usageDenied = 'no usage here'
    world.missing = ['/']
    engineWorld(on, world)
    await start($)
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(140) })
    const shown = await readBand(ui)
    expect(shown.line).toBe('▸ ctx ? · load 6.7 · ?')
    expect(shown.colours).toEqual(['error', undefined, 'error'])
  })

  test('a bad pair of levels is said in the band', { options: { warn_percent: 95, critical_percent: 90 } }, async $ => {
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(140) })
    expect(await ui.find({ type: 'Text', text: /warn level \(95\) must be below critical level \(90\)/ })).toBeDefined()
  })

  test('a bad machine option is said in the band, and nothing is run', { options: { volumes: ' ' } }, async ($, on) => {
    mock.clock(on, { now: NOW })
    const seen = engineWorld(on, calmWorld())
    await start($)
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(140) })
    expect(await ui.find({ type: 'Text', text: 'Machine: list at least one volume, such as /.' })).toBeDefined()
    expect(seen.argvs).toEqual([])
  })
})

describe('tap to open, tap to close', () => {
  test('one press opens the pane, the next closes it; Esc is armed; the pane Close turns the lead back', async ($, on) => {
    mock.clock(on, { now: NOW })
    const seen = engineWorld(on, calmWorld())
    await start($)
    for (const surface of SURFACES) {
      const ui = await $.ui.mount({ plugin: 'hylla-usage', surface, ...band(60) })
      let shown = await readBand(ui)
      expect(shown.label).toBe('Open usage detail')
      expect(shown.line.startsWith('▸ ')).toBe(true)

      await ui.press({ key: 'band' })
      expect([...seen.panes]).toEqual(['hylla-usage'])
      shown = await readBand(ui)
      expect(shown.label).toBe('Close usage detail')
      expect(shown.line.startsWith('▾ ')).toBe(true)

      await ui.press({ key: 'band' })
      expect([...seen.panes]).toEqual([])
      shown = await readBand(ui)
      expect(shown.label).toBe('Open usage detail')

      expect(seen.opens.at(-1), 'every open asks for Esc to close it').toEqual({ focus: true, closeOnEscape: true })

      await ui.press({ key: 'band' })
      const pane = await $.ui.mount({ plugin: 'hylla-usage', surface, ...PANE })
      await pane.press({ key: 'close' })
      expect([...seen.panes]).toEqual([])
      expect((await readBand(ui)).line.startsWith('▸ '), 'the pane Close turns the lead back').toBe(true)
      await pane.unmount()
      await ui.unmount()
    }
  })

  test('/usage-detail toggles too', async ($, on) => {
    mock.clock(on, { now: NOW })
    const seen = engineWorld(on, calmWorld())
    await start($)
    const typed = {
      command: 'usage-detail',
      args: '',
      origin: { kind: 'composer' as const },
      presentation: { isFullscreen: true, columns: 120 },
    }
    expect(await $.command.run(typed)).toMatchObject({ text: 'Usage detail opened.' })
    expect([...seen.panes]).toEqual(['hylla-usage'])
    expect(await $.command.run(typed)).toMatchObject({ text: 'Usage detail closed.' })
    expect([...seen.panes]).toEqual([])
  })
})

describe('machine', () => {
  test('the Machine tab shows load and each volume free and total', {
    options: { volumes: '/,/Volumes/HyllaBuild', free_floor_gib: 250 },
  }, async ($, on) => {
    mock.clock(on, { now: NOW })
    const world = calmWorld()
    world.missing = ['/Volumes/HyllaBuild']
    engineWorld(on, world)
    await start($)
    for (const surface of SURFACES) {
      const ui = await $.ui.mount({ plugin: 'hylla-usage', surface, ...PANE })
      await ui.press({ key: 'tab:machine' })
      expect((await ui.find({ type: 'Text', text: /^Load / }))?.text).toBe('Load 6.7')
      const root = await ui.find({ type: 'Text', text: /^\/: / })
      expect(root?.text).toBe('/: 235 GiB free of 926 GiB (low, under 250 GiB)')
      expect(root?.props.color).toBe('error')
      expect((await ui.find({ type: 'Text', text: /^\/Volumes\/HyllaBuild: / }))?.text).toBe(
        '/Volumes/HyllaBuild: read failed (df exit 1: df: /Volumes/HyllaBuild: No such file or directory)',
      )
      expect(await ui.find({ type: 'Text', text: /Read every 5 s/ })).toBeDefined()
      await ui.press({ key: 'tab:context' })
      await ui.unmount()
    }
  })

  test('one alert line for the model and one toast only while over', async ($, on) => {
    const clock = mock.clock(on, { now: NOW })
    const world = calmWorld()
    const seen = engineWorld(on, world)
    await start($)
    expect(seen.argvs).toContainEqual(['sysctl', '-n', 'vm.loadavg'])
    expect(seen.argvs).toContainEqual(['df', '-k', '-P', '/'])
    expect((await compose($)).map(one => one.id)).toEqual(['intro'])
    expect(seen.toasts).toEqual([])

    world.load = '{ 40.00 30.00 20.00 }'
    await clock.advance(5000)
    const sections = await compose($)
    expect(sections.map(one => one.id)).toEqual(['intro', 'hylla-usage:machine-alert'])
    expect(sections[1]).toEqual({
      id: 'hylla-usage:machine-alert',
      text: 'Machine under strain: load 40.0 is over 36.',
      scope: 'session',
    })
    expect(seen.toasts).toEqual(['Machine: load 40.0 is over 36'])

    await clock.advance(5000)
    expect(seen.toasts, 'no second toast while still over').toHaveLength(1)

    world.load = '{ 2.00 3.00 2.00 }'
    await clock.advance(5000)
    expect((await compose($)).map(one => one.id)).toEqual(['intro'])
    expect(seen.statuses).toEqual([])
  })

  test('declared limits and volumes: a low listed volume alerts, on the declared interval', {
    options: { volumes: '/,/Volumes/HyllaBuild', free_floor_gib: 50, load_alert: 100, interval_seconds: 2 },
  }, async ($, on) => {
    const clock = mock.clock(on, { now: NOW })
    const world = calmWorld()
    world.freeKiB = 30 * KIB_PER_GIB
    world.load = '{ 40.00 1.00 1.00 }'
    const seen = engineWorld(on, world)
    await start($)
    const line = (await compose($)).find(one => one.id === 'hylla-usage:machine-alert')?.text
    expect(line).toBe(
      'Machine under strain: / has 30.0 GiB free, under 50 GiB; /Volumes/HyllaBuild has 30.0 GiB free, under 50 GiB.',
    )
    const ui = await $.ui.mount({ plugin: 'hylla-usage', surface: 'terminal', ...band(140) })
    expect((await readBand(ui)).line).toContain('load 40.0 · 30G (low) · HyllaBuild 30G (low)')
    const runs = seen.argvs.length
    await clock.advance(2000)
    expect(seen.argvs.length, 'the declared interval drives the refresh').toBeGreaterThan(runs)
  })

  test('a failed machine read is never an alert', { options: { volumes: '/nope' } }, async ($, on) => {
    mock.clock(on, { now: NOW })
    const world = calmWorld()
    world.load = 'garbage'
    world.missing = ['/nope']
    engineWorld(on, world)
    on('process.run', { argv: ['uptime'] }, () => ({ value: run(1, '') }))
    await start($)
    expect((await compose($)).map(one => one.id)).toEqual(['intro'])
  })
})

describe('pane', () => {
  test('counts MCP calls and drills into a server', async ($, on) => {
    mock.clock(on, { now: NOW })
    engineWorld(on, calmWorld())
    on('tool.call', () => ({ result: 'ok', text: 'ok' }))
    await $.tool.call({ tool: 'mcp__linear__create_issue', title: 'a' })
    await $.tool.call({ tool: 'mcp__linear__create_issue', title: 'b' })
    await $.tool.call({ tool: 'mcp__graphify__query_graph', question: 'c' })
    await start($)

    for (const surface of SURFACES) {
      const ui = await $.ui.mount({ plugin: 'hylla-usage', surface, ...PANE })
      await ui.press({ key: 'refresh' })
      expect(await ui.find({ type: 'Text', text: /50\.0k of 200\.0k tokens \(25%\)/ })).toBeDefined()
      expect(await ui.find({ type: 'Text', text: 'System prompt' })).toBeDefined()
      expect((await ui.find({ type: 'Text', text: /^5-hour limit/ }))?.text).toBe('5-hour limit 8%, resets in 2h 10m')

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
