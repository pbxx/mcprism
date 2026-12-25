import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig(({ mode }) => {
  const tauri = mode === 'tauri'
  return {
    base: './',
    publicDir: 'assets',
    plugins: [vue()],
    server: tauri ? { host: '127.0.0.1', port: 1420, strictPort: true } : undefined,
    build: {
      outDir: tauri ? 'tauri-dist' : 'dist',
    },
  }
})
