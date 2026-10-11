import type { SessionContextBreakdown, SessionContextUsage, SessionRateLimit } from 'claude-code'

import type { UsageDetail, UsageFigures, UsageServer } from '../types'

export type Level = 'ok' | 'warn' | 'critical'

export type Levels = { warn: number; critical: number }

/** One piece of the band: its words and how loud it is. */
export type BandPart = { key: string; text: string; level: Level }

const LIMIT_NAMES: Record<string, string> = { five_hour: '5h', seven_day: 'Week' }

/** Reads the two levels from the plugin's options; a bad pair is an error, never a guess. */
export function readLevels(options: Readonly<Record<string, unknown>>): Levels | string {
  const warn = Number(options.warn_percent ?? 70)
  const critical = Number(options.critical_percent ?? 90)
  if (!Number.isFinite(warn) || !Number.isFinite(critical)) {
    return 'Usage: the warn and critical levels must be numbers.'
  }
  if (warn >= critical) {
    return `Usage: warn level (${warn}) must be below critical level (${critical}).`
  }
  return { warn, critical }
}

export function levelOf(percent: number, levels: Levels): Level {
  if (percent >= levels.critical) return 'critical'
  if (percent >= levels.warn) return 'warn'
  return 'ok'
}

/** Turns a wait into short words: `12m`, `2h 10m`, `3d 4h`. */
export function untilText(resetsAt: string | undefined, now: number): string | undefined {
  if (resetsAt === undefined) return undefined
  const at = Date.parse(resetsAt)
  if (!Number.isFinite(at)) return undefined
  const minutes = Math.max(0, Math.round((at - now) / 60_000))
  if (minutes < 60) return `${minutes}m`
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return `${hours}h ${minutes % 60}m`
  return `${Math.floor(hours / 24)}d ${hours % 24}h`
}

function percentText(percent: number): string {
  return `${Math.round(percent)}%`
}

function loudWord(level: Level): string {
  if (level === 'critical') return ' (very high)'
  if (level === 'warn') return ' (high)'
  return ''
}

/** The band's pieces from the figures; colour is never the only sign of a level. */
export function bandParts(figures: UsageFigures, levels: Levels, now: number): BandPart[] {
  const parts: BandPart[] = []
  if (figures.contextPercent === undefined) {
    parts.push({ key: 'context', text: 'Context: no reading yet', level: 'ok' })
  } else {
    const level = levelOf(figures.contextPercent, levels)
    parts.push({
      key: 'context',
      text: `Context ${percentText(figures.contextPercent)}${loudWord(level)}`,
      level,
    })
  }
  const shown = figures.limits.filter(limit => LIMIT_NAMES[limit.kind] !== undefined)
  if (shown.length === 0) {
    parts.push({ key: 'limits', text: 'Limits: none reported', level: 'ok' })
  }
  for (const kind of ['five_hour', 'seven_day']) {
    const limit = shown.find(one => one.kind === kind)
    if (limit === undefined) continue
    const level = levelOf(limit.percentUsed, levels)
    const until = untilText(limit.resetsAt, now)
    const reset = until === undefined ? '' : `, resets in ${until}`
    parts.push({
      key: kind,
      text: `${LIMIT_NAMES[kind]} ${percentText(limit.percentUsed)}${loudWord(level)}${reset}`,
      level,
    })
  }
  return parts
}

/** The band's figures from what `session.measure` or `$.session.usage()` carries. */
export function toFigures(context: SessionContextUsage, rateLimits: readonly SessionRateLimit[]): UsageFigures {
  return {
    contextPercent: context.percent,
    contextTokens: context.tokens,
    contextWindow: context.window,
    limits: rateLimits.map(limit => ({
      kind: limit.kind,
      percentUsed: limit.percentUsed,
      resetsAt: limit.resetsAt,
    })),
  }
}

/** Token counts in short words: `850`, `1.2k`, `1.4M`. */
export function tokensText(tokens: number): string {
  if (tokens < 1000) return String(Math.round(tokens))
  if (tokens < 1_000_000) return `${(tokens / 1000).toFixed(1)}k`
  return `${(tokens / 1_000_000).toFixed(1)}M`
}

/** The pane's drill-down from a full context breakdown. */
export function toDetail(breakdown: SessionContextBreakdown): UsageDetail {
  return {
    model: breakdown.model,
    totalTokens: breakdown.totalTokens,
    maxTokens: breakdown.rawMaxTokens,
    percent: breakdown.percentage,
    categories: breakdown.categories.map(row => ({
      name: row.name,
      tokens: row.tokens,
      note: row.kind === 'deferred' ? 'loaded on demand, not in the window' : undefined,
    })),
    mcpTools: breakdown.mcpTools.map(tool => ({
      name: tool.name,
      serverName: tool.serverName,
      tokens: tool.tokens,
      isLoaded: tool.isLoaded,
    })),
    memory: breakdown.memoryFiles.map(file => ({ name: file.path, tokens: file.tokens, note: file.type })),
    skills: (breakdown.skills?.skillFrontmatter ?? []).map(skill => ({
      name: skill.name,
      tokens: skill.tokens,
      note: skill.pluginName ?? skill.source,
    })),
    skillsTotal:
      breakdown.skills === undefined
        ? undefined
        : {
            tokens: breakdown.skills.tokens,
            included: breakdown.skills.includedSkills,
            total: breakdown.skills.totalSkills,
          },
    agents: breakdown.agents.map(agent => ({ name: agent.agentType, tokens: agent.tokens, note: agent.source })),
    commands:
      breakdown.slashCommands === undefined
        ? undefined
        : {
            tokens: breakdown.slashCommands.tokens,
            included: breakdown.slashCommands.includedCommands,
            total: breakdown.slashCommands.totalCommands,
          },
  }
}

/** MCP tools grouped by server, each tool with its schema tokens and its calls this session. */
export function groupServers(
  tools: UsageDetail['mcpTools'],
  calls: Readonly<Record<string, number>>,
): UsageServer[] {
  const byName = new Map<string, UsageServer>()
  for (const tool of tools) {
    const server = byName.get(tool.serverName) ?? { name: tool.serverName, tokens: 0, calls: 0, tools: [] }
    const count = calls[tool.name] ?? 0
    server.tokens += tool.tokens
    server.calls += count
    server.tools.push({ name: tool.name, tokens: tool.tokens, calls: count, isLoaded: tool.isLoaded })
    byName.set(tool.serverName, server)
  }
  const servers = [...byName.values()]
  for (const server of servers) server.tools.sort((a, b) => b.tokens - a.tokens || a.name.localeCompare(b.name))
  return servers.sort((a, b) => b.tokens - a.tokens || a.name.localeCompare(b.name))
}

/** A tool's short name: `mcp__linear__create_issue` reads `create_issue`. */
export function shortToolName(name: string, server: string): string {
  const prefix = `mcp__${server}__`
  if (name.startsWith(prefix)) return name.slice(prefix.length)
  const parts = name.split('__')
  return parts.length >= 3 ? parts.slice(2).join('__') : name
}

/** Why a read failed, in plain words. */
export function errorText(what: string, error: unknown): string {
  const reason = error instanceof Error ? error.message : String(error)
  return `${what} failed: ${reason.slice(0, 200)}`
}
