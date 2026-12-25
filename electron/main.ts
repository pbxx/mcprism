import { readFileSync, renameSync, writeFileSync } from 'node:fs'
import { networkInterfaces } from 'node:os'
import { join } from 'node:path'
import { app, BrowserWindow, ipcMain } from 'electron'
import type { IpcMainEvent } from 'electron'
import { GameDig } from 'gamedig'
import { BEDROCK_PORT, DEFAULT_PORT_RANGE, isPortRange } from '../shared/desktop'
import type { DesktopCommand, DesktopEvent, DesktopState, NetworkInterface, ServerInfo } from '../shared/desktop'
import { MCProxy } from './mcproxy'

const isMac = process.platform === 'darwin'
const defaultInterface = { ifKey: 'default', ipv4: process.platform === 'win32' ? 'localhost' : '0.0.0.0' }
const stateFile = join(app.getPath('userData'), 'mcPrism-state.json')
const state: DesktopState = {
  serverList: [],
  activeServerIndex: -1,
  interfaceList: [],
  selectedInterface: defaultInterface,
  platform: process.platform,
  localPortRange: [...DEFAULT_PORT_RANGE],
}
let proxy: MCProxy | undefined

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
  const port = portText === undefined ? BEDROCK_PORT : Number(portText)
  if ((portText !== undefined && !/^\d+$/.test(portText)) || port < 1 || port > 65535) {
    throw new Error('Invalid address: Port must be a number between 1 and 65535.')
  }
  return { host, port }
}

async function activateProxy(index: number) {
  const server = Number.isInteger(index) ? state.serverList[index] : undefined
  if (!server || proxy) return

  proxy = await MCProxy.start({
    ...parseAddress(server.address),
    interfaceAddress: state.selectedInterface.ipv4,
    localPortRange: state.localPortRange,
  })
  state.activeServerIndex = index
  server.active = true
}

async function deactivateProxy() {
  if (!proxy) return

  await proxy.close()
  const server = state.serverList[state.activeServerIndex]
  if (server) server.active = false
  state.activeServerIndex = -1
  proxy = undefined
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
  refreshInterfaces()

  if (typeof saved.activeServerIndex === 'number' && saved.activeServerIndex >= 0) {
    try {
      await activateProxy(saved.activeServerIndex)
    } catch (error) {
      console.error('Could not restore the active proxy:', error)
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
    case 'deactivateProxy':
      await deactivateProxy()
      break
    case 'selectInterface':
    case 'selectPortRange': {
      const selected = message.command === 'selectInterface' ? state.interfaceList[message.index] : undefined
      const range = message.command === 'selectPortRange' ? message.newLocalPortRange : undefined
      if (!selected && !isPortRange(range)) return

      const activeIndex = state.activeServerIndex
      await deactivateProxy()
      if (selected) {
        state.selectedInterface = selected
        refreshInterfaces()
      }
      if (range) state.localPortRange = range
      try {
        await activateProxy(activeIndex)
      } catch (error) {
        saveState()
        throw error
      }
      break
    }
    default:
      return
  }
  saveState()
}

function reply(event: IpcMainEvent, message: DesktopEvent) {
  if (!event.sender.isDestroyed()) event.reply('fromMain', message)
}

// Serialize proxy and settings changes so UDP listeners and saved state stay in sync.
let pending = Promise.resolve()
ipcMain.on('toMain', (event, message: DesktopCommand) => {
  if (!message || typeof message.command !== 'string') return
  const window = BrowserWindow.fromWebContents(event.sender)
  if (message.command === 'closeWindow') {
    window?.close()
    return
  }
  if (message.command === 'minimizeWindow') {
    window?.minimize()
    return
  }

  pending = pending.then(async () => {
    try {
      if (message.command !== 'requestStateUpdate') await updateState(message)
    } catch (error) {
      reply(event, { command: 'showError', error: error instanceof Error ? error.message : String(error) })
    }
    reply(event, { command: 'updateState', state })
  }).catch((error) => console.error('Could not reply to the renderer:', error))
})

ipcMain.handle('getServerInfo', async (_event, address: string): Promise<ServerInfo> => {
  try {
    if (!state.serverList.some((server) => server.address === address)) throw new Error('Unknown server')
    const { host, port } = parseAddress(address)
    const result = await GameDig.query({ type: 'mbe', host, port })
    return { online: true, serverMotd: result.name, players: `${result.numplayers}/${result.maxplayers}` }
  } catch {
    return { online: false, serverMotd: '', players: '' }
  }
})

void app.whenReady().then(async () => {
  await restoreState()
  createWindow()
  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow()
  })
})

app.on('window-all-closed', () => {
  if (!isMac) app.quit()
})
