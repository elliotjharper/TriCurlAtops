import react from '@vitejs/plugin-react'
import { defineConfig } from 'electron-vite'

export default defineConfig({
  main: {},
  // A sandboxed preload cannot load packages from node_modules.
  // Its dependencies must be bundled.
  preload: { build: { externalizeDeps: false } },
  renderer: { plugins: [react()] }
})
