import { defineConfig } from '@playwright/test'

export default defineConfig({ testDir: 'e2e', timeout: 30_000, expect: { timeout: 5000 }, fullyParallel: true, workers: 4 })
