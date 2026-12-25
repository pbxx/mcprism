import { createApp } from 'vue'
import { createPinia } from 'pinia'

import App from './App.vue'
import router from './router'

import 'bootstrap-icons/font/bootstrap-icons.css'
import 'bootstrap/dist/css/bootstrap.min.css'
import './assets/main.css'

async function mount() {
  const screenshots = import.meta.env.MODE === 'screenshots'
    ? await import('./screenshot-desktop')
    : undefined
  screenshots?.installScreenshotDesktopApi()
  if (import.meta.env.MODE === 'tauri') {
    const { installTauriDesktopApi } = await import('./tauri-desktop')
    installTauriDesktopApi()
  }

  const app = createApp(App)
  app.use(createPinia())
  app.use(router)
  app.mount('#app')
  await screenshots?.captureScreenshots(router)
}

void mount()
