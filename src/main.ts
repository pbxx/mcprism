import { createApp } from 'vue'
import { createPinia } from 'pinia'

import App from './App.vue'
import router from './router'

import 'bootstrap-icons/font/bootstrap-icons.css'
import 'bootstrap/dist/css/bootstrap.min.css'
import './assets/main.css'

async function mount() {
  if (import.meta.env.MODE === 'tauri') {
    const { installTauriDesktopApi } = await import('./tauri-desktop')
    installTauriDesktopApi()
  }

  const app = createApp(App)
  app.use(createPinia())
  app.use(router)
  app.mount('#app')
}

void mount()
