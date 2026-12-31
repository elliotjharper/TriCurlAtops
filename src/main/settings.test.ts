import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { expect, it } from 'vitest'
import { SettingsFile } from './settings'

it('changes only the given settings, and survives a damaged file', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tern-settings-'))
  const file = path.join(dir, 'settings.json')
  new SettingsFile(file).update({ workspace: 'C:/work', timeoutSeconds: 5 })
  new SettingsFile(file).update({ theme: 'dark' })
  expect(new SettingsFile(file).current).toMatchObject({ workspace: 'C:/work', timeoutSeconds: 5, theme: 'dark' })
  expect(() => new SettingsFile(file).update({ timeoutSeconds: -1 })).toThrow()
  fs.writeFileSync(file, '{ broken')
  expect(new SettingsFile(file).current).toMatchObject({ workspace: null, theme: 'system' })
  fs.rmSync(dir, { recursive: true })
})
