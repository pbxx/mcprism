import { invoke } from '@tauri-apps/api/core'
import { nextTick } from 'vue'
import type { Router } from 'vue-router'
import type { DesktopApi, DesktopState, ServerInfo } from '../shared/desktop'

const mainServerMotd = 'A Bedrock server'

const screenshotState: DesktopState = {
  serverList: [
    { name: 'Survival world', address: 'bedrock.example.com:19132', active: true },
    { name: 'Creative world', address: 'creative.example.com:19132', active: false },
  ],
  activeServerIndex: 0,
  interfaceList: [
    { ifKey: 'default', ipv4: '192.168.1.24', selected: true },
    { ifKey: 'Wi-Fi', ipv4: '192.168.1.24', selected: false },
  ],
  selectedInterface: { ifKey: 'default', ipv4: '192.168.1.24' },
  platform: 'Windows',
  localPortRange: [49000, 65535],
  legacyRakNet: true,
  listeners: { netherNet: true, rakNet: true },
  listenerErrors: { netherNet: null, rakNet: null },
}

const serverInfo: Record<string, ServerInfo> = {
  'bedrock.example.com:19132': {
    online: true,
    serverMotd: mainServerMotd,
    players: '12/40',
  },
  'creative.example.com:19132': {
    online: true,
    serverMotd: 'Creative builds',
    players: '4/20',
  },
}

export function installScreenshotDesktopApi() {
  const api: DesktopApi = {
    send() {},
    subscribe(listener) {
      listener({ command: 'updateState', state: structuredClone(screenshotState) })
      return () => {}
    },
    async getServerInfo(address) {
      return serverInfo[address] ?? { online: false, serverMotd: '', players: '' }
    },
  }

  window.lancube = api
}

export async function captureScreenshots(router: Router) {
  let renderError: string | undefined
  try {
    await router.isReady()
    for (const [path, view, expectedText] of [
      ['/', 'main', mainServerMotd],
      ['/settings', 'settings', 'All adapters'],
    ] as const) {
      await router.replace(path)
      await nextTick()
      await Promise.all([
        document.fonts.ready,
        ...Array.from(document.images, (image) => image.decode()),
      ])
      // Give the WebView a paint between the DOM update and capture.
      await new Promise<void>((resolve) => requestAnimationFrame(() => {
        requestAnimationFrame(() => resolve())
      }))
      if (!document.querySelector('#app')?.textContent?.includes(expectedText)) {
        throw new Error(`The ${view} view did not render its fixture data`)
      }
      await invoke('capture_screenshot', { view })
    }
  } catch (error) {
    renderError = String(error)
  }
  await invoke('finish_screenshots', { error: renderError })
}
