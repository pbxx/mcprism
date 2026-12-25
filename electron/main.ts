import { readFileSync, renameSync, writeFileSync } from 'node:fs'
import { networkInterfaces } from 'node:os'
import { join } from 'node:path'
import { app, BrowserWindow, ipcMain } from 'electron'
import type { IpcMainEvent } from 'electron'
import { BEDROCK_PORT, DEFAULT_PORT_RANGE, isPortRange } from '../shared/desktop'
import type { DesktopCommand, DesktopEvent, DesktopState, NetworkInterface, ServerInfo } from '../shared/desktop'
import { LanListener } from './lan-listener'
import { queryNetherNet, queryRakNet } from './server-status'

const isMac = process.platform === 'darwin'
const defaultInterface = { ifKey: 'default', ipv4: '0.0.0.0' }
const stateFile = join(app.getPath('userData'), 'mcPrism-state.json')
const state: DesktopState = {
  serverList: [],
  activeServerIndex: -1,
  interfaceList: [],
  selectedInterface: defaultInterface,
  platform: process.platform,
  localPortRange: [...DEFAULT_PORT_RANGE],
  legacyRakNet: true,
  listeners: { netherNet: false, rakNet: false },
}
type Listener = keyof DesktopState['listeners']
const listeners: Partial<Record<Listener, LanListener>> = {}
const bothListeners: Listener[] = ['netherNet', 'rakNet']
let restoreError: string | undefined

function createWindow() {
  const appPath = app.getAppPath()
  const window = new BrowserWindow({
    width: 420,
    height: 750,
    titleBarStyle: 'hidden',
    titleBarOverlay: false,
    resizable: false,
    frame: isMac,
    webPreferences: {
      preload: join(appPath, 'electron-dist', 'preload.cjs'),
      contextIsolation: true,
      sandbox: true,
    },
  })

  void window.loadFile(join(appPath, 'vuedist', 'index.html'))
}

function refreshInterfaces() {
  const defaultEntry = { ...defaultInterface, selected: false }
  const list: NetworkInterface[] = [defaultEntry]
  for (const [ifKey, addresses] of Object.entries(networkInterfaces())) {
    for (const { address, family } of addresses ?? []) {
      if (family === 'IPv4' && !address.startsWith('127.0.0') && !address.startsWith('169.')) {
        list.push({ ifKey, ipv4: address, selected: false })
      }
    }
  }
  const selected = list.find(({ ifKey, ipv4 }) =>
    ifKey === state.selectedInterface.ifKey && ipv4 === state.selectedInterface.ipv4,
  ) ?? defaultEntry
  selected.selected = true
  state.selectedInterface = { ifKey: selected.ifKey, ipv4: selected.ipv4 }
  state.interfaceList = list
}

function parseAddress(address: string) {
  if (!address) throw new Error('No server address entered!')
  if (/\s/.test(address)) throw new Error('Invalid address: Spaces are not allowed.')

  const [host, portText, ...extra] = address.split(':')
  if (!host || extra.length) {
    throw new Error('Invalid address: Format must be <address> or <address>:<port>.')
  }
  if (host.length > 254 || !host.replace(/\.$/, '').split('.').every((label) =>
    /^[a-z\d](?:[a-z\d-]{0,61}[a-z\d])?$/i.test(label),
  )) {
    throw new Error('Invalid server hostname or IPv4 address.')
  }
  const port = portText === undefined ? BEDROCK_PORT : Number(portText)
  if ((portText !== undefined && !/^\d+$/.test(portText)) || port < 1 || port > 65535) {
    throw new Error('Invalid address: Port must be a number between 1 and 65535.')
  }
  return { host, port }
}

function updateListenerState() {
  for (const key of bothListeners) state.listeners[key] = listeners[key]?.active ?? false
}

function listenerChanged(key: Listener, listener: LanListener, error?: string) {
  enqueue(() => {
    if (quitting || listeners[key] !== listener) return
    if (listener.exited) delete listeners[key]
    updateListenerState()
    for (const window of BrowserWindow.getAllWindows()) {
      if (error) window.webContents.send('fromMain', { command: 'showError', error } satisfies DesktopEvent)
      window.webContents.send('fromMain', { command: 'updateState', state } satisfies DesktopEvent)
    }
  })
}

async function stopListeners(keys: Listener[]) {
  await Promise.all(keys.map(async (key) => {
    const listener = listeners[key]
    delete listeners[key]
    await listener?.close()
  }))
  updateListenerState()
}

async function startListeners(keys: Listener[]) {
  const server = state.serverList[state.activeServerIndex]
  if (!server) return
  const target = parseAddress(server.address)
  const adapter = state.selectedInterface.ipv4
  const enabled = keys.filter((key) => !listeners[key] && (key !== 'rakNet' || state.legacyRakNet))
  const outcomes = await Promise.allSettled(enabled.map(async (key) => {
    const changed = (listener: LanListener, error?: string) => listenerChanged(key, listener, error)
    listeners[key] = key === 'netherNet'
      ? await LanListener.netherNet(target, adapter, changed)
      : await LanListener.rakNet(target, adapter, state.localPortRange, changed)
  }))
  updateListenerState()
  const errors = outcomes.flatMap((outcome, index) => outcome.status === 'rejected'
    ? [`${enabled[index] === 'netherNet' ? 'NetherNet' : 'Legacy RakNet'}: ${errorMessage(outcome.reason)}`]
    : [])
  if (errors.length) throw new Error(errors.join('\n'))
}

async function activateProxy(index: number) {
  const server = Number.isInteger(index) ? state.serverList[index] : undefined
  if (!server) return
  if (index !== state.activeServerIndex) {
    await deactivateProxy()
    state.activeServerIndex = index
    server.active = true
  }
  await retryListeners()
}

async function retryListeners() {
  const inactive = bothListeners.filter((key) => !listeners[key]?.active)
  await stopListeners(inactive)
  await startListeners(inactive)
}

async function deactivateProxy() {
  await stopListeners(bothListeners)
  const server = state.serverList[state.activeServerIndex]
  if (server) server.active = false
  state.activeServerIndex = -1
}

function saveState() {
  const tempFile = `${stateFile}.tmp`
  writeFileSync(tempFile, JSON.stringify(state))
  renameSync(tempFile, stateFile)
}

async function restoreState() {
  let saved: Partial<DesktopState> = {}
  try {
    saved = JSON.parse(readFileSync(stateFile, 'utf8')) ?? {}
  } catch (error) {
    if (!(error instanceof Error && 'code' in error && error.code === 'ENOENT')) {
      console.error('Could not read the saved state:', error)
    }
  }

  state.serverList = (Array.isArray(saved.serverList) ? saved.serverList : []).map((server) => ({
    ...server,
    active: false,
  }))
  state.selectedInterface = saved.selectedInterface ?? defaultInterface
  state.localPortRange = isPortRange(saved.localPortRange) ? saved.localPortRange : [...DEFAULT_PORT_RANGE]
  state.legacyRakNet = typeof saved.legacyRakNet === 'boolean' ? saved.legacyRakNet : true
  refreshInterfaces()

  if (typeof saved.activeServerIndex === 'number' && saved.activeServerIndex >= 0) {
    try {
      await activateProxy(saved.activeServerIndex)
    } catch (error) {
      restoreError = errorMessage(error)
      console.error('Could not restore all active listeners:', error)
    }
  }
}

async function updateState(message: DesktopCommand) {
  switch (message.command) {
    case 'addServer': {
      const { host, port } = parseAddress(message.address)
      state.serverList.push({ name: message.name, address: `${host}:${port}`, active: false })
      break
    }
    case 'deleteServer': {
      const { index } = message
      if (!Number.isInteger(index) || index < 0 || index >= state.serverList.length) return
      if (index === state.activeServerIndex) await deactivateProxy()
      state.serverList.splice(index, 1)
      if (index < state.activeServerIndex) state.activeServerIndex--
      break
    }
    case 'activateProxy':
      await activateProxy(message.index)
      break
    case 'retryListeners':
      await retryListeners()
      break
    case 'deactivateProxy':
      await deactivateProxy()
      break
    case 'selectInterface': {
      const selected = state.interfaceList[message.index]
      if (!selected || selected.selected) return
      await stopListeners(bothListeners)
      state.selectedInterface = selected
      refreshInterfaces()
      await startListeners(bothListeners)
      break
    }
    case 'selectPortRange':
      if (!isPortRange(message.newLocalPortRange)) return
      await stopListeners(['rakNet'])
      state.localPortRange = message.newLocalPortRange
      await startListeners(['rakNet'])
      break
    case 'setLegacyRakNet': {
      if (typeof message.enabled !== 'boolean' || message.enabled === state.legacyRakNet) return
      state.legacyRakNet = message.enabled
      if (message.enabled) await startListeners(['rakNet'])
      else await stopListeners(['rakNet'])
      break
    }
    default:
      return
  }
}

function reply(event: IpcMainEvent, message: DesktopEvent) {
  if (!event.sender.isDestroyed()) event.reply('fromMain', message)
}

// Serialize proxy and settings changes so UDP listeners and saved state stay in sync.
let pending = Promise.resolve()
let quitting = false
let quitReady = false

function enqueue(action: () => void | Promise<void>) {
  pending = pending.then(action).catch((error) => console.error('Desktop operation failed:', error))
}

function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error)
}

ipcMain.on('toMain', (event, message: DesktopCommand) => {
  if (quitting || !message || typeof message.command !== 'string') return
  const window = BrowserWindow.fromWebContents(event.sender)
  if (message.command === 'closeWindow') {
    window?.close()
    return
  }
  if (message.command === 'minimizeWindow') {
    window?.minimize()
    return
  }

  enqueue(async () => {
    try {
      if (message.command === 'requestStateUpdate') {
        if (restoreError) {
          reply(event, { command: 'showError', error: restoreError })
          restoreError = undefined
        }
      } else {
        try {
          await updateState(message)
        } finally {
          saveState()
        }
      }
    } catch (error) {
      reply(event, { command: 'showError', error: errorMessage(error) })
    }
    reply(event, { command: 'updateState', state })
  })
})

ipcMain.handle('getServerInfo', async (_event, address: string): Promise<ServerInfo> => {
  try {
    if (!state.serverList.some((server) => server.address === address)) throw new Error('Unknown server')
    const target = parseAddress(address)
    const result = await Promise.any([
      queryNetherNet(target).then(({ info }) => ({ name: info.name, numplayers: info.players, maxplayers: info.maxPlayers })),
      queryRakNet(target),
    ])
    return { online: true, serverMotd: result.name, players: `${result.numplayers}/${result.maxplayers}` }
  } catch {
    return { online: false, serverMotd: '', players: '' }
  }
})

const initialized = app.whenReady().then(async () => {
  try {
    writeFileSync(join(app.getPath('userData'), 'lan-listeners.log'), '')
  } catch (error) {
    console.error('Could not open the listener log:', error)
  }
  await restoreState()
  if (quitting) return
  createWindow()
  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow()
  })
})

app.on('before-quit', (event) => {
  if (quitReady) return
  event.preventDefault()
  if (quitting) return
  quitting = true
  void Promise.allSettled([initialized, pending])
    .then(() => stopListeners(bothListeners))
    .finally(() => {
      quitReady = true
      app.quit()
    })
})

app.on('window-all-closed', () => {
  if (!isMac) app.quit()
})
