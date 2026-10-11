/** One volume's free space, or why it could not be read. */
export type MachineVolume = { path: string; freeGiB?: number; error?: string }

/** One read of the machine. */
export type MachineReading = { load?: number; loadError?: string; volumes: MachineVolume[] }

declare module 'claude-code' {
  interface PluginState {
    'hylla-machine': {
      reading: MachineReading | null
      alert: string | null
      over: string[]
    }
  }
}
