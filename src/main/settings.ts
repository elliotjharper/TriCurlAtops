import fs from 'node:fs'
import { settingsSchema, type Settings } from '../shared/model'

export class SettingsFile {
  current: Settings

  constructor(private readonly file: string) {
    let stored: unknown = {}
    try {
      stored = JSON.parse(fs.readFileSync(file, 'utf8'))
    } catch {
      // A missing or damaged file falls back to the defaults.
    }
    this.current = settingsSchema.catch(() => settingsSchema.parse({})).parse(stored)
  }

  update(patch: Partial<Settings>): Settings {
    this.current = settingsSchema.parse({ ...this.current, ...patch })
    fs.writeFileSync(`${this.file}.tmp`, JSON.stringify(this.current, null, 2))
    fs.renameSync(`${this.file}.tmp`, this.file)
    return this.current
  }
}
