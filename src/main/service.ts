import { randomUUID } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import type { Collection, SendResult } from '../shared/api'
import { toCurl } from '../shared/curl'
import type { ImportPlan, RequestDefinition, Settings, Variables } from '../shared/model'
import { History } from './history'
import { HttpFailure, sendHttp, viewBody } from './http'
import { prepare, PrepareError } from './prepare'
import { SettingsFile } from './settings'
import { folderName, Store } from './store'

const contentType = (headers: [string, string][]): string =>
  headers.find(([name]) => name.toLowerCase() === 'content-type')?.[1] ?? ''

/** Everything the app does that needs no window. */
export class Service {
  readonly settings: SettingsFile
  readonly history: History
  /** Explains, once, why the last workspace could not be opened. */
  notice = ''
  store: Store
  private readonly running = new Map<string, AbortController>()

  constructor(
    private readonly dataDir: string,
    private readonly trash: (file: string) => Promise<void>
  ) {
    fs.mkdirSync(dataDir, { recursive: true })
    this.settings = new SettingsFile(path.join(dataDir, 'settings.json'))
    this.history = new History(path.join(dataDir, 'history'))
    this.history.prune(this.settings.current.historyDays)
    const { workspace } = this.settings.current
    try {
      this.store = this.openStore(workspace)
    } catch (error) {
      this.notice = `${workspace} could not be opened. ${(error as Error).message}`
      this.settings.update({ workspace: null })
      this.store = this.openStore(null)
    }
  }

  private openStore(workspace: string | null): Store {
    if (workspace && !fs.existsSync(workspace)) throw new Error('The folder has moved or been deleted.')
    return new Store(workspace ?? path.join(this.dataDir, 'collection'), this.trash)
  }

  openWorkspace(workspace: string | null): void {
    this.store = this.openStore(workspace)
    const recent = this.settings.current.recentWorkspaces
    this.settings.update({
      workspace,
      recentWorkspaces: workspace ? [workspace, ...recent.filter((other) => other !== workspace)].slice(0, 10) : recent
    })
  }

  forgetWorkspace(workspace: string): Settings {
    return this.settings.update({
      recentWorkspaces: this.settings.current.recentWorkspaces.filter((other) => other !== workspace)
    })
  }

  collection(): Collection {
    const isWorkspace = this.settings.current.workspace !== null
    return {
      path: this.store.root,
      name: isWorkspace ? path.basename(this.store.root) : 'My requests',
      isWorkspace,
      tree: this.store.tree(),
      environments: this.store.environments()
    }
  }

  private variables(environmentId: string): { name: string; variables: Variables } {
    const { shared, environments } = this.store.environments()
    const environment = environments.find(({ id }) => id === environmentId)
    return { name: environment?.name ?? '', variables: { ...shared, ...environment?.variables } }
  }

  async send(sendId: string, requestId: string | null, definition: RequestDefinition, environmentId: string): Promise<SendResult> {
    const at = Date.now()
    const controller = new AbortController()
    this.running.set(sendId, controller)
    const temporary = this.history.bodyFile(`${randomUUID()}.part`)
    let environment = ''
    const failed = (failure: Pick<Extract<SendResult, { ok: false }>, 'stage' | 'code' | 'message'> & Partial<SendResult>): SendResult => ({
      ok: false, historyId: null, at, host: '', missing: [], sent: null, ...failure
    } as SendResult)
    const record = (url: string, result: SendResult): number =>
      this.history.add(
        {
          at, method: definition.method, url, environment, requestId,
          status: result.ok ? result.status : null,
          ms: result.ok ? Math.round(result.timing.total) : null,
          definition: JSON.stringify(definition),
          result: JSON.stringify(result.ok ? { ...result, body: { kind: 'empty' } } : result),
          bodyBytes: result.ok ? result.bodyBytes : 0
        },
        temporary
      )

    try {
      const active = this.variables(environmentId)
      environment = active.name
      const prepared = prepare(definition, this.store.inherited(requestId), active.variables)
      const { timeoutSeconds, followRedirects, proxy, noProxy, caFile, insecureHosts } = this.settings.current
      const response = await sendHttp(prepared, {
        timeoutSeconds, followRedirects, proxy, noProxy, caFile, insecureHosts,
        signal: controller.signal,
        bodyFile: temporary
      })
      const result: SendResult = {
        ok: true, historyId: 0, at, ...response,
        body: viewBody(temporary, response.bodyBytes, contentType(response.headers))
      }
      result.historyId = record(prepared.url, result)
      return result
    } catch (error) {
      if (error instanceof HttpFailure) {
        const { stage, code, message, host, sent } = error
        const result = failed({ stage, code, message, host, sent })
        if (code !== 'CANCELLED') result.historyId = record(sent.url, result)
        return result
      }
      if (error instanceof PrepareError) {
        const { message, missing } = error
        return failed({ stage: missing.length ? 'variables' : 'prepare', code: missing.length ? 'UNSET_VARIABLE' : 'NOT_READY', message, missing })
      }
      return failed({ stage: 'prepare', code: (error as NodeJS.ErrnoException).code ?? 'UNKNOWN', message: (error as Error).message })
    } finally {
      this.running.delete(sendId)
      fs.rmSync(temporary, { force: true })
    }
  }

  cancel(sendId: string): void {
    this.running.get(sendId)?.abort()
  }

  /** Builds a cURL command, leaving unset variables as they are written. */
  curl(requestId: string | null, definition: RequestDefinition, environmentId: string): { command: string; missing: string[] } {
    const inherited = this.store.inherited(requestId)
    const { variables } = this.variables(environmentId)
    try {
      return { command: toCurl(prepare(definition, inherited, variables)), missing: [] }
    } catch (error) {
      if (!(error instanceof PrepareError) || !error.missing.length) throw error
      const named = Object.fromEntries(error.missing.map((name) => [name, `__${name}__`]))
      return { command: toCurl(prepare(definition, inherited, { ...variables, ...named })), missing: error.missing }
    }
  }

  historyEntry(id: number): { definition: RequestDefinition; requestId: string | null; result: SendResult } | null {
    const entry = this.history.get(id)
    if (!entry) return null
    const result = { ...(JSON.parse(entry.result) as SendResult), historyId: id }
    if (result.ok) result.body = viewBody(this.history.bodyFile(id), result.bodyBytes, contentType(result.headers))
    return { definition: JSON.parse(entry.definition) as RequestDefinition, requestId: entry.requestId, result }
  }

  /** Adds the requests in a folder named after the document. Variables that already have a value keep it. */
  async applyImport({ title, requests, variables }: ImportPlan): Promise<void> {
    const taken = new Set(this.store.tree().folders.map((folder) => folder.toLowerCase()))
    const base = folderName(title.slice(0, 60))
    let root = base
    for (let n = 2; taken.has(root.toLowerCase()); n++) root = `${base} ${n}`
    for (const { folder, definition } of requests) {
      this.store.create(folder ? `${root}/${folderName(folder.slice(0, 60))}` : root, definition)
    }
    const environments = this.store.environments()
    await this.store.saveEnvironments({ ...environments, shared: { ...variables, ...environments.shared } })
  }
}
