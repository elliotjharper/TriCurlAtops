import type { CHANNELS } from './constants'
import type { Environments, FolderSettings, ImportPlan, RequestDefinition, Settings } from './model'

export interface RequestRow {
  id: string
  folder: string
  name: string
  method: string
  url: string
}

export interface Tree {
  folders: string[]
  requests: RequestRow[]
  problems: { id: string; message: string }[]
}

export interface Collection {
  /** The folder that holds the collection. */
  path: string
  name: string
  isWorkspace: boolean
  tree: Tree
  environments: Environments
}

export type Stage = 'variables' | 'prepare' | 'dns' | 'connect' | 'tls' | 'response' | 'download'

export interface Timing {
  dns: number
  connect: number
  tls: number
  wait: number
  download: number
  total: number
}

export type BodyView =
  | { kind: 'empty' }
  | { kind: 'text'; text: string; truncated: boolean }
  | { kind: 'image'; dataUrl: string }
  | { kind: 'binary' }

export interface Sent {
  method: string
  url: string
  headers: [string, string][]
  body: string
}

export type SendResult =
  | {
      ok: true
      historyId: number
      at: number
      status: number
      statusText: string
      headers: [string, string][]
      redirects: { status: number; url: string }[]
      timing: Timing
      bodyBytes: number
      body: BodyView
      sent: Sent
    }
  | {
      ok: false
      historyId: number | null
      at: number
      stage: Stage
      code: string
      message: string
      host: string
      missing: string[]
      sent: Sent | null
    }

export interface HistoryRow {
  id: number
  at: number
  method: string
  url: string
  environment: string
  /** Null when no response arrived. */
  status: number | null
  ms: number | null
}

export type WriteOutcome = { ok: true; hash: string } | { ok: false; disk: RequestDefinition; hash: string }

type Result<T> = Promise<T>

export interface TernApi {
  boot(): Result<{ settings: Settings; collection: Collection; notice: string }>
  refresh(): Result<Collection>
  openWorkspace(path: string | null): Result<{ settings: Settings; collection: Collection }>
  pickWorkspace(): Result<{ settings: Settings; collection: Collection } | null>
  forgetWorkspace(path: string): Result<Settings>
  readRequest(id: string): Result<{ definition: RequestDefinition; hash: string }>
  /** Refuses to write when the file no longer matches the given hash. A null hash always writes. */
  writeRequest(id: string, definition: RequestDefinition, hash: string | null): Result<WriteOutcome>
  createRequest(folder: string, definition: RequestDefinition): Result<string>
  relocateRequest(id: string, folder: string, name: string): Result<string>
  removeItem(id: string): Result<void>
  createFolder(parent: string, name: string): Result<string>
  renameFolder(id: string, name: string): Result<string>
  readFolder(id: string): Result<FolderSettings>
  writeFolder(id: string, folder: FolderSettings): Result<void>
  writeEnvironments(environments: Environments): Result<Environments>
  updateSettings(patch: Partial<Settings>): Result<Settings>
  send(sendId: string, requestId: string | null, definition: RequestDefinition, environmentId: string): Result<SendResult>
  cancel(sendId: string): Result<void>
  copyCurl(requestId: string | null, definition: RequestDefinition, environmentId: string): Result<string[]>
  copyText(text: string): Result<void>
  saveBody(historyId: number): Result<string | null>
  history(search: string): Result<HistoryRow[]>
  historyEntry(id: number): Result<{ definition: RequestDefinition; requestId: string | null; result: SendResult } | null>
  clearHistory(): Result<void>
  planOpenApi(): Result<ImportPlan | null>
  applyImport(plan: ImportPlan): Result<Collection>
  pickFile(): Result<string | null>
  flushed(): Result<void>
}

type Missing = Exclude<keyof TernApi, (typeof CHANNELS)[number]> | Exclude<(typeof CHANNELS)[number], keyof TernApi>
/** Fails to compile when the channel list and the API disagree. */
export const channelsMatchApi: [Missing] extends [never] ? true : Missing = true
