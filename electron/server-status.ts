import { GameDig } from 'gamedig'

export interface ServerTarget {
  host: string
  port: number
}

interface NetherNetMetadata {
  name: string
  version: string
  protocol: number
  players: number
  maxPlayers: number
}

function isNetherNetMetadata(value: unknown): value is NetherNetMetadata {
  if (value === null || typeof value !== 'object') return false
  const { name, version, protocol, players, maxPlayers } = value as Partial<NetherNetMetadata>
  return typeof name === 'string' && !!name && typeof version === 'string' && !!version &&
    typeof protocol === 'number' && Number.isInteger(protocol) && protocol > 0 &&
    typeof players === 'number' && Number.isInteger(players) && players >= 0 &&
    typeof maxPlayers === 'number' && Number.isInteger(maxPlayers) && maxPlayers >= 0
}

export async function queryNetherNet({ host, port }: ServerTarget) {
  const failures: string[] = []
  for (const scheme of ['https', 'http'] as const) {
    try {
      const response = await fetch(`${scheme}://${host}:${port}/v1/join`, {
        redirect: 'error',
        signal: AbortSignal.timeout(3500),
      })
      if (response.status !== 200) {
        await response.body?.cancel()
        throw new Error(`HTTP ${response.status}`)
      }
      const reader = response.body?.getReader()
      const decoder = new TextDecoder()
      let json = ''
      let size = 0
      if (!reader) throw new Error('Empty response')
      try {
        for (;;) {
          const { value, done } = await reader.read()
          if (done) break
          size += value.byteLength
          if (size > 65536) throw new Error('Response is too large')
          json += decoder.decode(value, { stream: true })
        }
      } finally {
        await reader.cancel()
      }
      const info: unknown = JSON.parse(json + decoder.decode())
      if (!isNetherNetMetadata(info)) throw new Error('Invalid server metadata')
      return { info, https: scheme === 'https' }
    } catch (error) {
      const cause = error instanceof Error && error.cause ? error.cause : error
      failures.push(`${scheme.toUpperCase()}: ${cause instanceof Error ? cause.message : String(cause)}`)
    }
  }
  throw new Error(`No NetherNet metadata from ${host}:${port} (${failures.join('; ')})`)
}

export function queryRakNet({ host, port }: ServerTarget) {
  // The default `mbe` query also accepts Java and GameSpy replies. Only a
  // RakNet pong is evidence that the legacy listener can forward this target.
  const options = {
    type: 'mbe', protocol: 'minecraftbedrock', host, port, ipFamily: 4 as const,
    givenPortOnly: true, maxRetries: 1, socketTimeout: 2500, attemptTimeout: 3500,
  }
  return GameDig.query(options)
}
