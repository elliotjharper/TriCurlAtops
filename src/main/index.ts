import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import {
  app,
  BrowserWindow,
  clipboard,
  dialog,
  ipcMain,
  Menu,
  nativeTheme,
  net,
  protocol,
  shell,
  type OpenDialogOptions
} from 'electron'
import { z } from 'zod'
import type { TernApi } from '../shared/api'
import { CHANNELS } from '../shared/constants'
import { environmentsSchema, folderSchema, importPlanSchema, requestSchema } from '../shared/model'
import { planOpenApi } from './openapi'
import { Service } from './service'

const APP_ORIGIN = 'app://tern'
const RENDERER_DIR = path.join(__dirname, '../renderer')
const devUrl = app.isPackaged ? undefined : process.env['ELECTRON_RENDERER_URL']
const trustedOrigin = devUrl ? new URL(devUrl).origin : APP_ORIGIN

const CSP =
  "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'"

// Tests set this so they never touch real data.
if (process.env['TERN_DATA_DIR']) app.setPath('userData', process.env['TERN_DATA_DIR'])

// Electron only accepts scheme privileges before the app is ready.
protocol.registerSchemesAsPrivileged([
  { scheme: 'app', privileges: { standard: true, secure: true, supportFetchAPI: true } }
])

let window: BrowserWindow | undefined
let service: Service

function serveRenderer(): void {
  protocol.handle('app', async (request) => {
    const { host, pathname } = new URL(request.url)
    const file = path.join(RENDERER_DIR, decodeURIComponent(pathname === '/' ? '/index.html' : pathname))
    const relative = path.relative(RENDERER_DIR, file)
    const inside = relative !== '' && !relative.startsWith('..') && !path.isAbsolute(relative)
    if (host !== 'tern' || !inside) return new Response('Not found', { status: 404 })

    const response = await net.fetch(pathToFileURL(file).toString())
    const headers = new Headers(response.headers)
    headers.set('Content-Security-Policy', CSP)
    return new Response(response.body, { status: response.status, headers })
  })
}

async function pick(options: OpenDialogOptions): Promise<string | null> {
  const { canceled, filePaths } = await dialog.showOpenDialog(window!, options)
  return canceled ? null : (filePaths[0] ?? null)
}

const applyTheme = (): void => void (nativeTheme.themeSource = service.settings.current.theme)

const opened = () => ({ settings: service.settings.current, collection: service.collection() })

const id = z.string().max(1000)
const requestId = id.nullable()

/** Each channel pairs a check on its arguments with the function that handles them. */
const handlers: { [K in keyof TernApi]: [z.ZodType<Parameters<TernApi[K]>>, (...args: Parameters<TernApi[K]>) => unknown] } = {
  boot: [z.tuple([]), () => ({ ...opened(), notice: service.notice })],
  refresh: [z.tuple([]), () => service.collection()],
  openWorkspace: [z.tuple([z.string().nullable()]), (folder) => (service.openWorkspace(folder), opened())],
  pickWorkspace: [
    z.tuple([]),
    async () => {
      const folder = await pick({ title: 'Choose a workspace folder', properties: ['openDirectory', 'createDirectory'] })
      return folder && (service.openWorkspace(folder), opened())
    }
  ],
  forgetWorkspace: [z.tuple([z.string()]), (folder) => service.forgetWorkspace(folder)],
  readRequest: [z.tuple([id]), (request) => service.store.read(request)],
  writeRequest: [z.tuple([id, requestSchema, z.string().nullable()]), (...args) => service.store.save(...args)],
  createRequest: [z.tuple([id, requestSchema]), (...args) => service.store.create(...args)],
  relocateRequest: [z.tuple([id, id, z.string()]), (...args) => service.store.relocate(...args)],
  removeItem: [z.tuple([id]), (item) => service.store.remove(item)],
  createFolder: [z.tuple([id, z.string()]), (...args) => service.store.createFolder(...args)],
  renameFolder: [z.tuple([id, z.string()]), (...args) => service.store.renameFolder(...args)],
  readFolder: [z.tuple([id]), (folder) => service.store.readFolder(folder)],
  writeFolder: [z.tuple([id, folderSchema]), (...args) => service.store.writeFolder(...args)],
  writeEnvironments: [z.tuple([environmentsSchema]), (environments) => service.store.saveEnvironments(environments)],
  updateSettings: [
    // The settings schema fills in defaults, so parsing a patch with it would reset every other setting.
    z.tuple([z.looseObject({})]),
    (patch) => {
      const settings = service.settings.update(patch)
      applyTheme()
      return settings
    }
  ],
  send: [z.tuple([z.string(), requestId, requestSchema, z.string()]), (...args) => service.send(...args)],
  cancel: [z.tuple([z.string()]), (sendId) => service.cancel(sendId)],
  copyCurl: [
    z.tuple([requestId, requestSchema, z.string()]),
    (...args) => {
      const { command, missing } = service.curl(...args)
      clipboard.writeText(command)
      return missing
    }
  ],
  copyText: [z.tuple([z.string()]), (text) => clipboard.writeText(text)],
  saveBody: [
    z.tuple([z.number().int()]),
    async (historyId) => {
      const entry = service.historyEntry(historyId)
      if (!entry?.result.ok) return null
      const type = entry.result.headers.find(([name]) => name.toLowerCase() === 'content-type')?.[1] ?? ''
      const last = new URL(entry.result.sent.url).pathname.split('/').pop()?.replace(/[^\w.-]/g, '_') || 'response'
      const extension = /json/i.test(type) ? '.json' : /html/i.test(type) ? '.html' : /xml/i.test(type) ? '.xml' : ''
      const { canceled, filePath } = await dialog.showSaveDialog(window!, {
        defaultPath: path.extname(last) ? last : last + extension
      })
      if (canceled || !filePath) return null
      fs.copyFileSync(service.history.bodyFile(historyId), filePath)
      return filePath
    }
  ],
  history: [z.tuple([z.string()]), (search) => service.history.list(search)],
  historyEntry: [z.tuple([z.number().int()]), (entry) => service.historyEntry(entry)],
  clearHistory: [z.tuple([]), () => service.history.clear()],
  planOpenApi: [
    z.tuple([]),
    async () => {
      const file = await pick({ properties: ['openFile'], filters: [{ name: 'OpenAPI 3', extensions: ['yaml', 'yml', 'json'] }] })
      return file && planOpenApi(fs.readFileSync(file, 'utf8'))
    }
  ],
  applyImport: [
    z.tuple([importPlanSchema]),
    async (plan) => {
      await service.applyImport(plan)
      return service.collection()
    }
  ],
  pickFile: [z.tuple([]), () => pick({ properties: ['openFile'] })],
  flushed: [z.tuple([]), () => window?.destroy()]
}

function registerHandlers(): void {
  for (const channel of CHANNELS) {
    const [schema, handle] = handlers[channel] as [z.ZodType<unknown[]>, (...args: unknown[]) => unknown]
    ipcMain.handle(`tern:${channel}`, (event, ...args: unknown[]) => {
      if (event.senderFrame?.origin !== trustedOrigin) throw new Error('Untrusted sender')
      return handle(...schema.parse(args))
    })
  }
}

function createWindow(): void {
  window = new BrowserWindow({
    width: 1360,
    height: 860,
    minWidth: 760,
    minHeight: 480,
    title: 'Tern',
    autoHideMenuBar: true,
    backgroundColor: nativeTheme.shouldUseDarkColors ? '#16191c' : '#ffffff',
    webPreferences: {
      preload: path.join(__dirname, '../preload/index.js'),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false
    }
  })
  const { webContents } = window
  webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
  webContents.on('will-navigate', (event) => event.preventDefault())
  // The page saves a moment after each edit, so it gets a chance to finish before the window goes.
  window.on('close', (event) => {
    if (webContents.isCrashed()) return
    event.preventDefault()
    webContents.send('tern:flush')
    setTimeout(() => window?.destroy(), 2000)
  })
  window.on('closed', () => (window = undefined))
  void window.loadURL(devUrl ?? `${APP_ORIGIN}/`)
}

// Two copies would overwrite each other's settings and history.
if (!app.requestSingleInstanceLock()) app.quit()
else {
  app.on('second-instance', () => {
    if (window?.isMinimized()) window.restore()
    window?.focus()
  })
  void app.whenReady().then(() => {
    Menu.setApplicationMenu(
      Menu.buildFromTemplate([
        { role: 'fileMenu' },
        { role: 'editMenu' },
        { label: 'View', submenu: [{ role: 'zoomIn' }, { role: 'zoomOut' }, { role: 'resetZoom' }, { role: 'togglefullscreen' }, { role: 'toggleDevTools' }] }
      ])
    )
    service = new Service(app.getPath('userData'), (file) => shell.trashItem(file))
    applyTheme()
    registerHandlers()
    serveRenderer()
    createWindow()
    app.on('activate', () => {
      if (!window) createWindow()
    })
  })
  app.on('window-all-closed', () => app.quit())
  app.on('quit', () => service?.history.close())
}
