export interface SavedServer {
  name: string
  address: string
  active: boolean
}

export interface NetworkInterface {
  ifKey: string
  ipv4: string
  selected: boolean
}

export type PortRange = [low: number, high: number]

export const DEFAULT_PORT_RANGE: Readonly<PortRange> = [49000, 65535]
export const BEDROCK_PORT = 19132
export const NETHERNET_PORT = 7551

export function isPortRange(value: unknown): value is PortRange {
  if (!Array.isArray(value) || value.length !== 2) return false

  const [low, high] = value
  return Number.isInteger(low) && Number.isInteger(high) &&
    low >= 0 && high <= 65535 && low <= high &&
    !(low === high && (low === BEDROCK_PORT || low === NETHERNET_PORT))
}

export interface DesktopState {
  serverList: SavedServer[]
  activeServerIndex: number
  interfaceList: NetworkInterface[]
  selectedInterface: Pick<NetworkInterface, 'ifKey' | 'ipv4'>
  platform: string
  localPortRange: PortRange
  legacyRakNet: boolean
  listeners: { netherNet: boolean; rakNet: boolean }
  listenerErrors?: { netherNet: string | null; rakNet: string | null }
}

export type DesktopCommand =
  | { command: 'requestStateUpdate' | 'deactivateProxy' | 'retryListeners' | 'closeWindow' | 'minimizeWindow' }
  | { command: 'addServer'; address: string; name: string }
  | { command: 'deleteServer' | 'activateProxy' | 'selectInterface'; index: number }
  | { command: 'selectPortRange'; newLocalPortRange: PortRange }
  | { command: 'setLegacyRakNet'; enabled: boolean }

export type DesktopEvent =
  | { command: 'updateState'; state: DesktopState }
  | { command: 'showError'; error: string }

export interface ServerInfo {
  online: boolean
  serverMotd: string
  players: string
}

export interface DesktopApi {
  send(command: DesktopCommand): void
  subscribe(listener: (event: DesktopEvent) => void): (() => void) | Promise<() => void>
  getServerInfo(address: string): Promise<ServerInfo>
}
