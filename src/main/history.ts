import fs from 'node:fs'
import path from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import type { HistoryRow } from '../shared/api'

const MAX_BODY_BYTES = 1024 ** 3

export interface HistoryRecord {
  at: number
  method: string
  url: string
  environment: string
  status: number | null
  ms: number | null
  requestId: string | null
  definition: string
  /** The result as JSON, without its body. */
  result: string
  bodyBytes: number
}

/** Keeps what was sent and received. Details are in SQLite and each response body is a file beside it. */
export class History {
  private readonly db: DatabaseSync
  private readonly bodies: string

  constructor(directory: string) {
    this.bodies = path.join(directory, 'bodies')
    fs.mkdirSync(this.bodies, { recursive: true })
    this.db = new DatabaseSync(path.join(directory, 'history.db'))
    this.db.exec(`pragma journal_mode = wal;
      create table if not exists history (
        id integer primary key autoincrement, at integer not null, method text not null, url text not null,
        environment text not null, status integer, ms integer, requestId text,
        definition text not null, result text not null, bodyBytes integer not null)`)
  }

  bodyFile(name: string | number): string {
    return path.join(this.bodies, String(name))
  }

  /** Stores a record and takes over the body from the temporary file, when there is one. */
  add(record: HistoryRecord, temporary: string): number {
    const { lastInsertRowid } = this.db
      .prepare(
        `insert into history (at, method, url, environment, status, ms, requestId, definition, result, bodyBytes)
         values (:at, :method, :url, :environment, :status, :ms, :requestId, :definition, :result, :bodyBytes)`
      )
      .run({ ...record })
    const id = Number(lastInsertRowid)
    if (record.status === null) fs.rmSync(temporary, { force: true })
    else fs.renameSync(temporary, this.bodyFile(id))
    return id
  }

  /** Finds entries that contain every word of the search, newest first. */
  list(search: string): HistoryRow[] {
    const words = search.split(/\s+/).filter(Boolean)
    const where = words
      .map(() => `(method || ' ' || url || ' ' || environment || ' ' || ifnull(status, 'no reply')) like ? escape '\\'`)
      .join(' and ')
    return this.db
      .prepare(`select id, at, method, url, environment, status, ms from history ${where && `where ${where}`} order by id desc limit 500`)
      .all(...words.map((word) => `%${word.replace(/[\\%_]/g, '\\$&')}%`)) as unknown as HistoryRow[]
  }

  get(id: number): HistoryRecord | undefined {
    return this.db.prepare('select * from history where id = ?').get(id) as unknown as HistoryRecord | undefined
  }

  /** Removes entries older than the given days, then the oldest ones while bodies take more than 1 GB. */
  prune(days: number, now = Date.now(), maxBytes = MAX_BODY_BYTES): void {
    this.db.prepare('delete from history where at < ?').run(now - days * 86_400_000)
    this.db
      .prepare(
        `delete from history where id in (
           select id from (select id, sum(bodyBytes) over (order by id desc) as total from history) where total > ?)`
      )
      .run(maxBytes)
    const kept = new Set((this.db.prepare('select id from history').all() as { id: number }[]).map(({ id }) => String(id)))
    for (const file of fs.readdirSync(this.bodies)) if (!kept.has(file)) fs.rmSync(this.bodyFile(file), { force: true })
  }

  clear(): void {
    this.db.exec('delete from history')
    for (const file of fs.readdirSync(this.bodies)) fs.rmSync(this.bodyFile(file), { force: true })
  }

  close(): void {
    this.db.close()
  }
}
