import { spawn } from 'node:child_process'
import type { ChildProcessWithoutNullStreams } from 'node:child_process'
import { randomInt } from 'node:crypto'
import { appendFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { app } from 'electron'
import { BEDROCK_PORT, NETHERNET_PORT } from '../shared/desktop'
import type { PortRange } from '../shared/desktop'
import { queryNetherNet, queryRakNet } from './server-status'
import type { ServerTarget } from './server-status'

type Transport = 'NetherNet' | 'RakNet'
type ListenerChanged = (listener: LanListener, error?: string) => void

export class LanListener {
  active = false
  private stopping = false
  private readonly closed: Promise<void>

  private constructor(private readonly child: ChildProcessWithoutNullStreams) {
    this.closed = new Promise((resolve) => child.once('close', () => resolve()))
    child.stdin.on('error', () => {}) // A child can exit before we close its pipe.
  }

  private static async launch(transport: Transport, adapter: string, args: string[], changed: ListenerChanged) {
    const platform = { win32: 'win', darwin: 'mac', linux: 'linux' }[process.platform as string]
    const directory = app.isPackaged
      ? join(process.resourcesPath, 'nethernet')
      : join(app.getAppPath(), 'helper-dist', `${platform}-${process.arch}`)
    const executable = join(directory, process.platform === 'win32' ? 'nethernet-proxy.exe' : 'nethernet-proxy')
    const child = spawn(executable, ['-mcprism-parent', '-v', '-lan-ip', adapter === '0.0.0.0' ? '' : adapter, ...args], {
      windowsHide: true,
    })
    const listener = new LanListener(child)
    const readyMessage = transport === 'NetherNet' ? 'world announced' : 'RakNet listening'
    let lastError = ''
    let started = false
    const logFile = join(app.getPath('userData'), 'lan-listeners.log')

    try {
      await new Promise<void>((resolve, reject) => {
        const timeout = setTimeout(() => reject(new Error(lastError || 'Timed out waiting for listener readiness')), 10000)
        const log = (line: string) => {
          // Keep signaling diagnostics, but omit routine packet traffic and payloads.
          if (line.includes(' level=DEBUG ') &&
            !/ level=DEBUG msg="(?:LAN discovery request|invalid LAN signaling packet|LAN signal for unknown world|invalid LAN signal)"/.test(line)) return
          console.info(`[${transport}] ${line}`)
          try {
            appendFileSync(logFile, `[${transport}] ${line}\n`)
          } catch (error) {
            console.error('Could not write listener log:', error)
          }
        }
        createInterface({ input: child.stderr }).on('line', (line) => {
          lastError = line
          log(line)
        })
        createInterface({ input: child.stdout }).on('line', (line) => {
          log(line)
          const match = /^time=\S+ level=(INFO|WARN|ERROR) msg="([^"]+)"/.exec(line)
          if (!match) return
          const [, level, message] = match
          if (level === 'ERROR') lastError = line.replace(/^time=\S+ level=ERROR msg=/, '')
          if (message === readyMessage) {
            listener.active = true
            clearTimeout(timeout)
            if (started) changed(listener)
            started = true
            resolve()
          } else if (message === 'world withdrawn' && started) {
            listener.active = false
            changed(listener, 'NetherNet stopped advertising because the upstream metadata is unavailable.')
          } else if (message === 'server info unavailable' && !started) {
            reject(new Error('Upstream metadata became unavailable during startup; see lan-listeners.log.'))
          }
        })
        child.on('error', (error) => {
          lastError = error.message
          reject(error)
        })
        child.once('close', (code, signal) => {
          clearTimeout(timeout)
          listener.active = false
          const detail = lastError || `helper exited (${signal ?? code})`
          if (!started) reject(new Error(detail))
          else if (!listener.stopping) changed(listener, `${transport}: ${detail}`)
        })
      })
      return listener
    } catch (error) {
      await listener.close()
      throw error
    }
  }

  static async netherNet(target: ServerTarget, adapter: string, changed: ListenerChanged) {
    const { https } = await queryNetherNet(target)
    const configDir = mkdtempSync(join(app.getPath('temp'), 'mcprism-nethernet-'))
    const config = join(configDir, 'config.json')
    try {
      writeFileSync(config, JSON.stringify({ worlds: [{ ...target, https }] }))
      return await this.launch('NetherNet', adapter, ['-config', config], changed)
    } finally {
      // The helper reads its configuration before binding.
      try {
        rmSync(configDir, { recursive: true, force: true })
      } catch (error) {
        console.error('Could not remove the helper configuration:', error)
      }
    }
  }

  static async rakNet(target: ServerTarget, adapter: string, [low, high]: PortRange, changed: ListenerChanged) {
    try {
      await queryRakNet(target)
    } catch {
      throw new Error('Upstream did not answer a RakNet query.')
    }
    const reserved = [NETHERNET_PORT, BEDROCK_PORT].filter((port) => low <= port && port <= high)
    let port = randomInt(low, high + 1 - reserved.length)
    for (const excluded of reserved) {
      if (port >= excluded) port++
    }
    return this.launch('RakNet', adapter, ['-raknet', `${target.host}:${target.port}`, '-secondary-port', String(port)], changed)
  }

  async close() {
    this.stopping = true
    this.child.stdin.end()
    const kill = setTimeout(() => this.child.kill('SIGKILL'), 1500)
    try {
      await this.closed
    } finally {
      clearTimeout(kill)
    }
  }

  get exited() {
    return this.child.exitCode !== null || this.child.signalCode !== null
  }
}
