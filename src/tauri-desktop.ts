import { invoke, isTauri } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import type { DesktopApi, DesktopEvent, DesktopState, ServerInfo } from '../shared/desktop'

interface Snapshot {
  revision: number
  serverRevision: number
  interfaceRevision: number
  state: DesktopState
  diagnostics: string[]
}

export function installTauriDesktopApi() {
  if (isTauri()) window.lancube = createTauriDesktopApi()
}

function createTauriDesktopApi(): DesktopApi {
  const listeners = new Set<(event: DesktopEvent) => void>()
  let latest: Snapshot | undefined

  function publish(event: DesktopEvent) {
    for (const listener of listeners) listener(event)
  }

  function accept(snapshot: Snapshot) {
    if (latest && snapshot.revision <= latest.revision) return
    const diagnostics = latest ? [] : snapshot.diagnostics
    latest = snapshot
    publish({ command: 'updateState', state: snapshot.state })
    if (diagnostics.length) publish({ command: 'showError', error: diagnostics.join('\n') })
  }

  return {
    async subscribe(listener) {
      listeners.add(listener)
      try {
        if (latest) listener({ command: 'updateState', state: latest.state })
        const unlisten = await getCurrentWebviewWindow().listen<Snapshot>('lancube-snapshot', ({ payload }) => {
          accept(payload)
        })
        return () => {
          listeners.delete(listener)
          unlisten()
        }
      } catch (error) {
        listeners.delete(listener)
        throw error
      }
    },
    send(command) {
      const listRevision = command.command === 'selectInterface'
        ? latest?.interfaceRevision
        : latest?.serverRevision

      void invoke<Snapshot | null>('desktop_command', { command, listRevision })
        .then((snapshot) => {
          if (snapshot) accept(snapshot)
        })
        .catch((error: unknown) => {
          publish({ command: 'showError', error: String(error) })
        })
    },
    getServerInfo(address) {
      return invoke<ServerInfo>('get_server_info', { address })
    },
  }
}
