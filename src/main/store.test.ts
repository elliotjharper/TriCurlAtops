import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { requestSchema } from '../shared/model'
import { slug, Store } from './store'

let root: string
let store: Store
const make = (patch: object) => requestSchema.parse(patch)
const file = (id: string) => path.join(root, 'requests', id)

beforeEach(() => {
  root = fs.mkdtempSync(path.join(os.tmpdir(), 'tern-store-'))
  store = new Store(root, async (target) => fs.rmSync(target, { recursive: true }))
})
afterEach(() => fs.rmSync(root, { recursive: true }))

describe('requests', () => {
  it('writes a short file and reads the same request back', () => {
    const definition = make({
      name: 'Create payment', method: 'POST', url: '{{baseUrl}}/v1/payments',
      headers: [{ name: 'A', value: '1' }, { name: 'B', value: '2', enabled: false }],
      body: { type: 'json', text: '{\n  "amount": 1250\n}\n' }
    })
    const id = store.create('payments', definition)
    expect(id).toBe('payments/create-payment.yaml')
    expect(fs.readFileSync(file(id), 'utf8')).toBe(`name: Create payment
method: POST
url: "{{baseUrl}}/v1/payments"
headers:
  - name: A
    value: "1"
  - name: B
    value: "2"
    enabled: false
body:
  type: json
  text: |
    {
      "amount": 1250
    }
`)
    expect(store.read(id).definition).toEqual(definition)
  })

  it('keeps keys it does not know', () => {
    fs.writeFileSync(file('a.yaml'), 'url: x\nnotes: keep me\n')
    const { definition, hash } = store.read('a.yaml')
    store.save('a.yaml', { ...definition, url: 'y' }, hash)
    expect(fs.readFileSync(file('a.yaml'), 'utf8')).toContain('notes: keep me')
  })

  it('refuses to overwrite a file that changed on disk', () => {
    const id = store.create('', make({ url: 'one' }))
    const { definition, hash } = store.read(id)
    fs.writeFileSync(file(id), 'url: theirs\n')
    expect(store.save(id, { ...definition, url: 'mine' }, hash)).toMatchObject({ ok: false, disk: { url: 'theirs' } })
    expect(fs.readFileSync(file(id), 'utf8')).toBe('url: theirs\n')
    expect(store.save(id, { ...definition, url: 'mine' }, null).ok).toBe(true)
  })

  it('never reuses a file name and moves with the new name', () => {
    const a = store.create('', make({ name: 'Same' }))
    const b = store.create('', make({ name: 'Same' }))
    expect([a, b]).toEqual(['same.yaml', 'same-2.yaml'])
    expect(store.relocate(b, 'other', 'Same')).toBe('other/same-2.yaml')
    expect(store.relocate(a, '', 'New name')).toBe('new-name.yaml')
    expect(store.relocate('new-name.yaml', '', 'New name')).toBe('new-name.yaml')
  })

  it.each(['../x.yaml', 'a/../../x.yaml', '/x.yaml', 'a\\..\\x.yaml', 'C:/x.yaml'])('refuses the path %s', (id) => {
    expect(() => store.read(id)).toThrow('not inside')
  })

  it('lists a broken file as a problem and still lists the rest', () => {
    store.create('', make({ name: 'Good' }))
    fs.writeFileSync(file('bad.yaml'), 'method: "a b"\n')
    const tree = store.tree()
    expect(tree.requests.map((r) => r.name)).toEqual(['Good'])
    expect(tree.problems).toEqual([{ id: 'bad.yaml', message: 'method: is not a valid HTTP method' }])
  })

  it('names files that Windows accepts', () => {
    expect([slug('CON'), slug('Zoë / 1'), slug('日本')]).toEqual(['con-request', 'zoe-1', 'request'])
  })
})

describe('folders', () => {
  it('passes headers and auth down, with the inner folder winning', () => {
    store.createFolder('', 'a')
    store.createFolder('a', 'b')
    store.writeFolder('', { headers: [{ name: 'X', value: 'root' }, { name: 'Y', value: 'root' }], auth: { type: 'bearer', token: 't' } })
    store.writeFolder('a/b', { headers: [{ name: 'x', value: 'inner' }], auth: { type: 'inherit' } })
    const { headers, auth } = store.inherited('a/b/r.yaml')
    expect(headers.map((h) => h.value).sort()).toEqual(['inner', 'root'])
    expect(auth).toEqual({ type: 'bearer', token: 't' })
  })
  it('changes only the case of a name', () => {
    store.createFolder('', 'api')
    expect(store.renameFolder('api', 'API')).toBe('API')
    expect(store.tree().folders).toEqual(['API'])
  })
})

describe('environments', () => {
  it('adds, edits and removes them', async () => {
    const env = (id: string, name: string) => ({ id, name, protected: false, variables: { a: '1' } })
    const saved = await store.saveEnvironments({ shared: { s: 'x' }, environments: [env('', 'Local'), env('', 'Local')] })
    expect(saved.environments.map((e) => e.id)).toEqual(['local', 'local-2'])
    const next = await store.saveEnvironments({ shared: {}, environments: [{ ...saved.environments[1]!, name: 'Live', protected: true }] })
    expect(next).toEqual({ shared: {}, environments: [{ id: 'local-2', name: 'Live', protected: true, variables: { a: '1' } }] })
  })
  it('refuses a workspace from a newer version', () => {
    fs.writeFileSync(path.join(root, 'tern.yaml'), 'version: 2\n')
    expect(() => new Store(root, async () => {})).toThrow('newer version')
  })
})

it('lists 1,000 requests within the one second target', () => {
  for (let i = 0; i < 1000; i++) fs.writeFileSync(file(`r${i}.yaml`), `name: R${i}\nmethod: GET\nurl: https://a.test/${i}\n`)
  const start = performance.now()
  expect(store.tree().requests).toHaveLength(1000)
  expect(performance.now() - start).toBeLessThan(1000)
})
