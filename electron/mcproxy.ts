import { randomInt } from 'node:crypto'
import { createServer } from 'udp-proxy'
import { BEDROCK_PORT } from '../shared/desktop'
import type { PortRange } from '../shared/desktop'

interface ProxyOptions {
  host: string
  port: number
  interfaceAddress: string
  localPortRange: PortRange
}

function listen(options: ProxyOptions, localPort: number) {
  return new Promise<() => Promise<void>>((resolve, reject) => {
    const socket = createServer({
      address: options.host,
      port: options.port,
      localaddress: options.interfaceAddress,
      localport: localPort,
      timeOutTime: 10000,
    })

    let closed = false
    socket.once('close', () => { closed = true })
    socket.on('error', (error) => {
      reject(error)
      console.error('UDP listener error:', error)
    })
    socket.on('proxyError', (error) => console.error('UDP forwarding error:', error))
    socket.once('listening', () => {
      resolve(() => closed ? Promise.resolve() : new Promise((done) => socket.close(done)))
    })
  })
}

export class MCProxy {
  private constructor(
    private readonly closePrimary: () => Promise<void>,
    private readonly closeSecondary: () => Promise<void>,
  ) {}

  static async start(options: ProxyOptions) {
    const [low, high] = options.localPortRange
    const includesPrimary = low <= BEDROCK_PORT && BEDROCK_PORT <= high
    const pick = randomInt(low, high + (includesPrimary ? 0 : 1))
    const secondaryPort = includesPrimary && pick >= BEDROCK_PORT ? pick + 1 : pick

    const closePrimary = await listen(options, BEDROCK_PORT)
    try {
      const closeSecondary = await listen(options, secondaryPort)
      return new MCProxy(closePrimary, closeSecondary)
    } catch (error) {
      await closePrimary()
      throw error
    }
  }

  async close() {
    await Promise.all([this.closePrimary(), this.closeSecondary()])
  }
}
