import { contextBridge, ipcRenderer } from 'electron'
import type { IpcRendererEvent } from 'electron'
import type { DesktopApi, DesktopEvent } from '../shared/desktop'

const desktop: DesktopApi = {
  send: (command) => ipcRenderer.send('toMain', command),
  subscribe(listener) {
    const onEvent = (_event: IpcRendererEvent, message: DesktopEvent) => listener(message)
    ipcRenderer.on('fromMain', onEvent)
    return () => ipcRenderer.off('fromMain', onEvent)
  },
  getServerInfo: (address) => ipcRenderer.invoke('getServerInfo', address),
}

contextBridge.exposeInMainWorld('mcprism', desktop)
