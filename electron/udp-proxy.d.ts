declare module 'udp-proxy' {
  import type { EventEmitter } from 'node:events'

  interface ProxyOptions {
    address: string
    port: number
    localaddress: string
    localport: number
    timeOutTime: number
  }

  interface ProxySocket extends EventEmitter<{
    listening: []
    close: []
    error: [Error]
    proxyError: [Error]
  }> {
    close(callback: () => void): void
  }

  export function createServer(options: ProxyOptions): ProxySocket
}
