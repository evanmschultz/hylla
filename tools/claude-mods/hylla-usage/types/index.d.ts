/** One rate-limit window as the band shows it. */
export type UsageLimit = { kind: string; percentUsed: number; resetsAt?: string }

/** The figures the band draws, or why they could not be read. */
export type UsageFigures = {
  contextPercent?: number
  contextTokens?: number
  contextWindow?: number
  limits: UsageLimit[]
  error?: string
}

export type UsageRow = { name: string; tokens: number; note?: string }

export type UsageTool = { name: string; tokens: number; calls: number; isLoaded: boolean }

export type UsageServer = { name: string; tokens: number; calls: number; tools: UsageTool[] }

/** The context breakdown the pane draws, or why it could not be read. */
export type UsageDetail = {
  model: string
  totalTokens: number
  maxTokens: number
  percent: number
  categories: UsageRow[]
  mcpTools: { name: string; serverName: string; tokens: number; isLoaded: boolean }[]
  memory: UsageRow[]
  skills: UsageRow[]
  skillsTotal?: { tokens: number; included: number; total: number }
  agents: UsageRow[]
  commands?: { tokens: number; included: number; total: number }
  error?: string
}

/** One volume's free and total space, or why it could not be read. */
export type MachineVolume = { path: string; freeGiB?: number; totalGiB?: number; error?: string }

/** One read of the machine. */
export type MachineReading = { load?: number; loadError?: string; volumes: MachineVolume[] }

declare module 'claude-code' {
  interface PluginState {
    'hylla-usage': {
      figures: UsageFigures | null
      detail: UsageDetail | null
      calls: Record<string, number>
      tab: string
      server: string
      now: number
      isOpen: boolean
      reading: MachineReading | null
      alert: string | null
      over: string[]
    }
  }
}
