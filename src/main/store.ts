import { createHash } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { parse, stringify } from 'yaml'
import type { z } from 'zod'
import type { Tree, WriteOutcome } from '../shared/api'
import {
  environmentSchema,
  folderSchema,
  requestSchema,
  workspaceSchema,
  type Auth,
  type Environments,
  type FolderSettings,
  type Pair,
  type RequestDefinition
} from '../shared/model'

const FORMAT_VERSION = 1
const FOLDER_FILE = '_folder.yaml'

const hashOf = (text: string): string => createHash('sha256').update(text).digest('hex')

function parseAs<T extends z.ZodType>(schema: T, text: string): z.infer<T> {
  const result = schema.safeParse(parse(text) ?? {})
  if (result.success) return result.data
  const issue = result.error.issues[0]!
  throw new Error(`${issue.path.join('.') || 'File'}: ${issue.message}`)
}

const cleanPairs = <T extends Pair>(pairs: T[]): T[] =>
  pairs.map(({ enabled, ...pair }) => (enabled === false ? { ...pair, enabled } : pair) as T)

/** Leaves out every value that is already the default, so files stay short. */
function serialiseRequest({ name, method, url, disabledParams, headers, auth, body, ...unknown }: RequestDefinition): string {
  const out: Record<string, unknown> = { name, method, url }
  if (disabledParams.length) out['disabledParams'] = disabledParams.map(({ name, value }) => ({ name, value }))
  if (headers.length) out['headers'] = cleanPairs(headers)
  if (auth.type !== 'inherit') out['auth'] = auth
  if (body.type !== 'none') out['body'] = 'fields' in body ? { ...body, fields: cleanPairs(body.fields) } : body
  return stringify({ ...out, ...unknown }, { lineWidth: 0 })
}

export function slug(text: string): string {
  const base = text.normalize('NFKD').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 60)
  if (!base) return 'request'
  // Windows refuses these names whatever the extension.
  return /^(con|prn|aux|nul|com\d|lpt\d)$/.test(base) ? `${base}-request` : base
}

export function folderName(text: string): string {
  const name = text.replace(/[<>:"/\\|?*\u0000-\u001f]/g, ' ').replace(/\s+/g, ' ').trim().replace(/^[._]+|[. ]+$/g, '')
  if (!name) throw new Error('A folder needs a name.')
  return /^(con|prn|aux|nul|com\d|lpt\d)$/i.test(name) ? `${name} folder` : name
}

/**
 * Reads and writes one collection as YAML files.
 * An id is a path below the requests folder, always with forward slashes.
 */
export class Store {
  private readonly requests: string
  private readonly environmentsDir: string
  private readonly cache = new Map<string, { stamp: string; row: { name: string; method: string; url: string } }>()

  constructor(
    readonly root: string,
    private readonly trash: (file: string) => Promise<void>
  ) {
    this.requests = path.join(root, 'requests')
    this.environmentsDir = path.join(root, 'environments')
    const marker = path.join(root, 'tern.yaml')
    if (fs.existsSync(marker)) {
      const { version } = parseAs(workspaceSchema, fs.readFileSync(marker, 'utf8'))
      if (version > FORMAT_VERSION) throw new Error('This workspace was saved by a newer version of Tern.')
    }
    fs.mkdirSync(this.requests, { recursive: true })
    fs.mkdirSync(this.environmentsDir, { recursive: true })
    if (!fs.existsSync(marker)) this.write(marker, stringify({ version: FORMAT_VERSION }))
  }

  private locate(id: string): string {
    if (id !== '' && id.split('/').some((part) => part === '' || part === '.' || part === '..' || /[\\:]/.test(part))) {
      throw new Error(`"${id}" is not inside this collection.`)
    }
    return path.join(this.requests, id)
  }

  // A rename is atomic, so a crash cannot leave a half-written file.
  private write(file: string, text: string): void {
    const temporary = `${file}.${process.pid}.tmp`
    fs.writeFileSync(temporary, text)
    try {
      fs.renameSync(temporary, file)
    } catch (error) {
      fs.rmSync(temporary, { force: true })
      throw error
    }
  }

  private freeId(folder: string, base: string, current?: string): string {
    for (let n = 1; ; n++) {
      const id = `${folder ? `${folder}/` : ''}${base}${n > 1 ? `-${n}` : ''}.yaml`
      if (id === current || !fs.existsSync(this.locate(id))) return id
    }
  }

  tree(): Tree {
    const tree: Tree = { folders: [], requests: [], problems: [] }
    const visit = (folder: string): void => {
      const entries = fs.readdirSync(this.locate(folder), { withFileTypes: true })
      for (const entry of entries.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }))) {
        const id = folder ? `${folder}/${entry.name}` : entry.name
        if (entry.isDirectory()) {
          if (entry.name.startsWith('.')) continue
          tree.folders.push(id)
          visit(id)
        } else if (entry.name.endsWith('.yaml') && entry.name !== FOLDER_FILE) {
          try {
            const { mtimeMs, size } = fs.statSync(this.locate(id))
            const stamp = `${mtimeMs}:${size}`
            let cached = this.cache.get(id)
            if (cached?.stamp !== stamp) {
              const { name, method, url } = this.read(id).definition
              cached = { stamp, row: { name, method, url } }
              this.cache.set(id, cached)
            }
            tree.requests.push({ id, folder, ...cached.row })
          } catch (error) {
            tree.problems.push({ id, message: (error as Error).message.split('\n')[0]! })
          }
        }
      }
    }
    visit('')
    return tree
  }

  read(id: string): { definition: RequestDefinition; hash: string } {
    const text = fs.readFileSync(this.locate(id), 'utf8')
    return { definition: parseAs(requestSchema, text), hash: hashOf(text) }
  }

  save(id: string, definition: RequestDefinition, hash: string | null): WriteOutcome {
    const file = this.locate(id)
    const text = serialiseRequest(definition)
    if (hash !== null) {
      const disk = fs.readFileSync(file, 'utf8')
      const diskHash = hashOf(disk)
      if (diskHash === hashOf(text)) return { ok: true, hash: diskHash }
      if (diskHash !== hash) return { ok: false, disk: parseAs(requestSchema, disk), hash: diskHash }
    }
    this.write(file, text)
    return { ok: true, hash: hashOf(text) }
  }

  create(folder: string, definition: RequestDefinition): string {
    fs.mkdirSync(this.locate(folder), { recursive: true })
    const id = this.freeId(folder, slug(definition.name || 'request'))
    this.write(this.locate(id), serialiseRequest(definition))
    return id
  }

  relocate(id: string, folder: string, name: string): string {
    const { definition, hash } = this.read(id)
    if (definition.name !== name) this.save(id, { ...definition, name }, hash)
    const sameFolder = path.posix.dirname(id) === (folder || '.')
    // An unnamed request keeps its file name, because there is no name to take one from.
    const base = name && name !== definition.name ? slug(name) : path.posix.basename(id, '.yaml')
    const next = this.freeId(folder, base, sameFolder ? id : undefined)
    if (next !== id) {
      fs.mkdirSync(this.locate(folder), { recursive: true })
      fs.renameSync(this.locate(id), this.locate(next))
    }
    return next
  }

  async remove(id: string): Promise<void> {
    if (!id) throw new Error('The whole collection cannot be removed.')
    await this.trash(this.locate(id))
  }

  createFolder(parent: string, name: string): string {
    const id = `${parent ? `${parent}/` : ''}${folderName(name)}`
    if (fs.existsSync(this.locate(id))) throw new Error(`A folder called "${folderName(name)}" is already there.`)
    fs.mkdirSync(this.locate(id), { recursive: true })
    return id
  }

  renameFolder(id: string, name: string): string {
    const parent = path.posix.dirname(id)
    const next = `${parent === '.' ? '' : `${parent}/`}${folderName(name)}`
    if (next === id) return id
    // Changing only the case finds the folder itself on Windows and macOS.
    if (next.toLowerCase() !== id.toLowerCase() && fs.existsSync(this.locate(next))) {
      throw new Error(`A folder called "${folderName(name)}" is already there.`)
    }
    fs.renameSync(this.locate(id), this.locate(next))
    return next
  }

  readFolder(id: string): FolderSettings {
    const file = path.join(this.locate(id), FOLDER_FILE)
    return parseAs(folderSchema, fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '')
  }

  writeFolder(id: string, { headers, auth, ...unknown }: FolderSettings): void {
    const out: Record<string, unknown> = { ...unknown }
    if (headers.length) out['headers'] = cleanPairs(headers)
    if (auth.type !== 'inherit') out['auth'] = auth
    const file = path.join(this.locate(id), FOLDER_FILE)
    if (Object.keys(out).length) this.write(file, stringify(out, { lineWidth: 0 }))
    else fs.rmSync(file, { force: true })
  }

  /** Gets the headers and auth that a request takes from the folders around it. Inner folders win. */
  inherited(requestId: string | null): { headers: Pair[]; auth: Auth } {
    const headers = new Map<string, Pair>()
    let auth: Auth = { type: 'none' }
    const parts = requestId ? requestId.split('/').slice(0, -1) : []
    for (let depth = 0; depth <= parts.length; depth++) {
      const folder = parts.slice(0, depth).join('/')
      if (!fs.existsSync(this.locate(folder))) break
      const settings = this.readFolder(folder)
      for (const header of settings.headers) {
        if (header.enabled !== false && header.name) headers.set(header.name.toLowerCase(), header)
      }
      if (settings.auth.type !== 'inherit') auth = settings.auth
    }
    return { headers: [...headers.values()], auth }
  }

  environments(): Environments {
    const { variables } = parseAs(workspaceSchema, fs.readFileSync(path.join(this.root, 'tern.yaml'), 'utf8'))
    const environments = fs
      .readdirSync(this.environmentsDir)
      .filter((name) => name.endsWith('.yaml'))
      .map((name) => name.slice(0, -5))
      .sort()
      .map((id) => {
        const environment = parseAs(environmentSchema, fs.readFileSync(path.join(this.environmentsDir, `${id}.yaml`), 'utf8'))
        return { ...environment, id, name: environment.name || id }
      })
    return { shared: variables, environments }
  }

  async saveEnvironments({ shared, environments }: Environments): Promise<Environments> {
    const marker = path.join(this.root, 'tern.yaml')
    const current = parseAs(workspaceSchema, fs.readFileSync(marker, 'utf8'))
    this.write(marker, stringify({ ...current, variables: shared }, { lineWidth: 0 }))

    const before = this.environments().environments.map(({ id }) => id)
    const kept = new Set<string>()
    for (const { id, name, protected: guarded, variables, ...unknown } of environments) {
      let fileId = id
      if (!before.includes(id)) {
        const base = slug(name)
        fileId = base
        for (let n = 2; before.includes(fileId) || kept.has(fileId); n++) fileId = `${base}-${n}`
      }
      kept.add(fileId)
      const text = stringify({ name, ...(guarded && { protected: true }), variables, ...unknown }, { lineWidth: 0 })
      const file = path.join(this.environmentsDir, `${fileId}.yaml`)
      if (!fs.existsSync(file) || fs.readFileSync(file, 'utf8') !== text) this.write(file, text)
    }
    for (const id of before) if (!kept.has(id)) await this.trash(path.join(this.environmentsDir, `${id}.yaml`))
    return this.environments()
  }
}
