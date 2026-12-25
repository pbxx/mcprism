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

export function isPortRange(value: unknown): value is PortRange {
  if (!Array.isArray(value) || value.length !== 2) return false

  const [low, high] = value
  return Number.isInteger(low) && Number.isInteger(high) &&
    low >= 0 && high <= 65535 && low <= high &&
    !(low === BEDROCK_PORT && high === BEDROCK_PORT)
}

export interface DesktopState {
  serverList: SavedServer[]
  activeServerIndex: number
  interfaceList: NetworkInterface[]
  selectedInterface: Pick<NetworkInterface, 'ifKey' | 'ipv4'>
  platform: string
  localPortRange: PortRange
}

export type DesktopCommand =
  | { command: 'requestStateUpdate' | 'deactivateProxy' | 'closeWindow' | 'minimizeWindow' }
  | { command: 'addServer'; address: string; name: string }
  | { command: 'deleteServer' | 'activateProxy' | 'selectInterface'; index: number }
  | { command: 'selectPortRange'; newLocalPortRange: PortRange }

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
  subscribe(listener: (event: DesktopEvent) => void): () => void
  getServerInfo(address: string): Promise<ServerInfo>
}
