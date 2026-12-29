/// <reference types="vitest/config" />

import { readFileSync } from 'node:fs'

import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const appVersion = (JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as { version: string }).version

const apiTarget = process.env.VDS_API_PROXY_TARGET ?? 'http://127.0.0.1:8080'

// Names the control API accepts besides localhost and IP addresses. Vite checks
// the Host header too, so the development UI accepts the same names.
const allowedHosts = (process.env.VDS4E_ALLOWED_ORIGINS ?? '')
  .split(/[\s,]+/)
  .map((entry) => entry.replace(/^https?:\/\//i, '').replace(/\/$/, '').replace(/:\d*$/, '').toLowerCase())
  .filter((name) => name !== '')

export default defineConfig({
  plugins: [react()],
  define: {
    __APP_VERSION__: JSON.stringify(appVersion),
  },
  build: {
    outDir: '../../build/web',
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    allowedHosts,
    proxy: {
      '/api': {
        target: apiTarget,
        // Keep the browser's Host: the control API compares it with Origin to
        // refuse requests from other websites.
        changeOrigin: false,
        ws: true,
      },
    },
  },
  test: {
    environment: 'jsdom',
    setupFiles: './src/test/setup.ts',
    clearMocks: true,
  },
})
