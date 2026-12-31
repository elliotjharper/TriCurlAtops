import fs from 'node:fs'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { _electron as electron, test as base, type ElectronApplication, type Page } from '@playwright/test'

export interface Tern {
  dir: string
  data: string
  server: string
  start: () => Promise<{ app: ElectronApplication; page: Page }>
  /** Makes the next file or folder dialogs answer with this path. */
  answerDialogs: (app: ElectronApplication, file: string) => Promise<void>
}

/** Gives each test its own data folder and server, so nothing touches real data. */
export const test = base.extend<{ tern: Tern }>({
  tern: async ({}, use) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tern-e2e-'))
    const data = path.join(dir, 'data')
    const server = http.createServer((req, res) => {
      if (req.url === '/hang') return
      if (req.url === '/big') return void res.end(`[${Array.from({ length: 100_000 }, (_, i) => `{"id":${i},"name":"item ${i}"}`).join(',')}]`)
      let body = ''
      req.on('data', (chunk) => (body += chunk))
      req.on('end', () => {
        res.setHeader('Content-Type', 'application/json')
        res.end(JSON.stringify({ method: req.method, url: req.url, auth: req.headers.authorization, body, html: '<img src=x>' }))
      })
    })
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
    const apps: ElectronApplication[] = []
    await use({
      dir,
      data,
      server: `127.0.0.1:${(server.address() as AddressInfo).port}`,
      start: async () => {
        const app = await electron.launch({ args: ['.'], colorScheme: null, env: { ...process.env, TERN_DATA_DIR: data } as Record<string, string> })
        apps.push(app)
        await app.evaluate(({ shell }) => {
          shell.trashItem = async (file) => process.getBuiltinModule('node:fs').rmSync(file, { recursive: true })
        })
        const page = await app.firstWindow()
        page.setDefaultTimeout(5000)
        page.on('pageerror', (error) => console.error('Page error:', error))
        await page.getByRole('navigation', { name: 'Requests' }).waitFor()
        return { app, page }
      },
      answerDialogs: (app, file) =>
        app.evaluate(({ dialog }, answer) => {
          dialog.showOpenDialog = (async () => ({ canceled: false, filePaths: [answer] })) as typeof dialog.showOpenDialog
          dialog.showSaveDialog = (async () => ({ canceled: false, filePath: answer })) as typeof dialog.showSaveDialog
        }, file)
    })
    await Promise.all(apps.map((app) => app.close().catch(() => {})))
    server.closeAllConnections()
    server.close()
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  }
})
