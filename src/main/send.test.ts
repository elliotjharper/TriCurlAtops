import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import net, { type AddressInfo, type Server } from 'node:net'
import os from 'node:os'
import path from 'node:path'
import zlib from 'node:zlib'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import type { SendResult } from '../shared/api'
import { requestSchema } from '../shared/model'
import { bypassesProxy, DISPLAY_LIMIT_BYTES } from './http'
import { Service } from './service'

let dir: string
let service: Service
let base: string
let other: string
let secure: string
const servers: Server[] = []
const listen = async (server: Server): Promise<number> => {
  servers.push(server)
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  return (server.address() as AddressInfo).port
}

const handler: http.RequestListener = (req, res) => {
  const chunks: Buffer[] = []
  req.on('data', (chunk: Buffer) => chunks.push(chunk))
  req.on('end', () => {
    const body = Buffer.concat(chunks).toString()
    const to = (status: number, location: string) => res.writeHead(status, { location }).end()
    if (req.url === '/redirect') return to(302, '/echo')
    if (req.url === '/redirect-307') return to(307, '/echo')
    if (req.url === '/redirect-away') return to(302, `${other}/echo`)
    if (req.url === '/loop') return to(302, '/loop')
    if (req.url === '/redirect-file') return to(302, 'file:///etc/passwd')
    if (req.url === '/gzip') return res.writeHead(200, { 'content-encoding': 'gzip' }).end(zlib.gzipSync('squeezed'))
    if (req.url === '/bad-gzip') return res.writeHead(200, { 'content-encoding': 'gzip' }).end('not gzip')
    if (req.url === '/empty') return res.writeHead(204, { 'content-encoding': 'gzip' }).end()
    if (req.url === '/large') return res.end(Buffer.alloc(DISPLAY_LIMIT_BYTES + 10, 'x'))
    if (req.url === '/latin') return res.writeHead(200, { 'content-type': 'text/plain; charset=iso-8859-1' }).end(Buffer.from([0xe9]))
    if (req.url === '/binary') return res.end(Buffer.from([1, 0, 2]))
    if (req.url === '/png') return res.writeHead(200, { 'content-type': 'image/png' }).end(Buffer.from([137, 80, 78, 71, 0]))
    if (req.url === '/hang') return
    if (req.url === '/drop') return req.socket.destroy()
    if (req.url === '/half') {
      res.writeHead(200, { 'content-length': '100' }).write('part')
      return setTimeout(() => req.socket.destroy(), 20)
    }
    if (req.url === '/broken') return res.writeHead(500).end('broken')
    res.setHeader('Set-Cookie', ['a=1', 'b=2'])
    return res.end(JSON.stringify({ method: req.method, url: req.url, headers: req.headers, body }))
  })
}

const send = (patch: object, environment = '') => service.send('s', null, requestSchema.parse(patch), environment)
const get = (url: string) => send({ url: base + url })
const ok = (result: SendResult) => {
  if (!result.ok) throw new Error(`${result.stage} ${result.code} ${result.message}`)
  return { ...result, text: result.body.kind === 'text' ? result.body.text : '' }
}
const echo = (result: SendResult) => JSON.parse(ok(result).text)

beforeAll(async () => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tern-send-'))
  service = new Service(path.join(dir, 'data'), async (file) => fs.rmSync(file, { recursive: true }))
  base = `http://127.0.0.1:${await listen(http.createServer(handler))}`
  other = `http://127.0.0.1:${await listen(http.createServer(handler))}`
  const [key, cert] = [path.join(dir, 'key.pem'), path.join(dir, 'cert.pem')]
  execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-keyout', key,
    '-out', cert, '-days', '2', '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1'], { stdio: 'ignore', env: { ...process.env, MSYS_NO_PATHCONV: '1' } })
  secure = `https://127.0.0.1:${await listen(https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert) }, handler))}`
})
afterAll(() => {
  for (const server of servers) {
    if ('closeAllConnections' in server) (server as http.Server).closeAllConnections()
    server.close()
  }
  service.history.close()
  fs.rmSync(dir, { recursive: true })
})

describe('what is sent', () => {
  it('writes exactly the bytes it reports', async () => {
    let raw = ''
    const port = await listen(
      net.createServer((socket) => {
        socket.on('data', (data) => {
          raw += data
          if (raw.includes('{"a":1}')) socket.end('HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n')
        })
        socket.on('error', () => {})
      })
    )
    const result = ok(await send({
      method: 'POST', url: `127.0.0.1:${port}/a?b=1#c`, body: { type: 'json', text: '{"a":1}' },
      headers: [{ name: 'X-CaSe', value: '1' }, { name: 'X-CaSe', value: '2' }, { name: 'Off', value: 'x', enabled: false }]
    }))
    expect(raw).toBe(`POST /a?b=1 HTTP/1.1\r\n${result.sent.headers.map(([n, v]) => `${n}: ${v}\r\n`).join('')}\r\n{"a":1}`)
    expect(raw).toContain('X-CaSe: 1\r\nX-CaSe: 2')
    expect(raw).toContain('Content-Type: application/json')
    expect(raw).not.toContain('Off')
  })

  it('fills variables from the environment over the shared ones', async () => {
    const saved = await service.store.saveEnvironments({
      shared: { base, who: 'shared' }, environments: [{ id: '', name: 'Test', protected: false, variables: { who: 'test' } }]
    })
    expect(echo(await send({ url: '{{base}}/{{who}}' })).url).toBe('/shared')
    expect(echo(await send({ url: '{{base}}/{{who}}' }, saved.environments[0]!.id)).url).toBe('/test')
  })

  it('stops when a variable is unset', async () => {
    expect(await send({ url: '{{nope}}/x', headers: [{ name: 'A', value: '{{gone}}' }] })).toMatchObject({
      ok: false, stage: 'variables', missing: ['gone', 'nope']
    })
  })

  it('adds each kind of auth, and lets a written header win', async () => {
    const auth = async (a: object, headers: object[] = []) => echo(await send({ url: base, auth: a, headers }))
    expect((await auth({ type: 'basic', username: 'é', password: 'p' })).headers.authorization).toBe(`Basic ${Buffer.from('é:p').toString('base64')}`)
    expect((await auth({ type: 'bearer', token: 't' }, [{ name: 'authorization', value: 'mine' }])).headers.authorization).toBe('mine')
    expect((await auth({ type: 'apikey', name: 'k', value: 'a b', in: 'query' })).url).toBe('/?k=a%20b')
  })

  it('sends forms and files', async () => {
    const file = path.join(dir, 'up.txt')
    fs.writeFileSync(file, 'file text')
    const form = echo(await send({ method: 'POST', url: base, body: { type: 'form', fields: [{ name: 'a', value: 'x&y' }] } }))
    expect(form.body).toBe('a=x%26y')
    const multi = echo(await send({
      method: 'POST', url: base, body: { type: 'multipart', fields: [{ name: 'n', value: '1' }, { name: 'f', value: file, file: true }] }
    }))
    expect(multi.headers['content-type']).toMatch(/^multipart\/form-data; boundary=/)
    expect(Number(multi.headers['content-length'])).toBe(Buffer.byteLength(multi.body))
    expect(multi.body).toMatch(/name="f"; filename="up.txt"[^]*file text/)
    expect(echo(await send({ method: 'PUT', url: base, body: { type: 'file', path: file } })).body).toBe('file text')
    expect(await send({ method: 'PUT', url: base, body: { type: 'file', path: `${file}.gone` } })).toMatchObject({ ok: false, stage: 'prepare' })
  })
})

describe('what comes back', () => {
  it('keeps repeated headers and treats a 500 as a response', async () => {
    expect(ok(await get('/echo')).headers.filter(([n]) => n === 'Set-Cookie').map(([, v]) => v)).toEqual(['a=1', 'b=2'])
    expect(ok(await get('/broken'))).toMatchObject({ status: 500, text: 'broken' })
  })
  it('decodes compression and character sets', async () => {
    expect(ok(await get('/gzip')).text).toBe('squeezed')
    expect(ok(await get('/latin')).text).toBe('é')
    expect(ok(await get('/empty')).body.kind).toBe('empty')
    expect(await get('/bad-gzip')).toMatchObject({ ok: false, stage: 'download' })
  })
  it('recognises binary and images', async () => {
    expect(ok(await get('/binary')).body.kind).toBe('binary')
    expect(ok(await get('/png')).body).toEqual({ kind: 'image', dataUrl: 'data:image/png;base64,iVBORwA=' })
  })
  it('shows the start of a large body and keeps all of it', async () => {
    const result = ok(await get('/large'))
    expect(result.body).toMatchObject({ truncated: true })
    expect(result.text).toHaveLength(DISPLAY_LIMIT_BYTES)
    expect(fs.statSync(service.history.bodyFile(result.historyId)).size).toBe(DISPLAY_LIMIT_BYTES + 10)
  })
})

describe('redirects', () => {
  const post = (url: string) => send({ method: 'POST', url: base + url, auth: { type: 'bearer', token: 't' }, body: { type: 'text', text: 'hi' } })
  it('turns a 302 POST into a GET and repeats a 307', async () => {
    expect(echo(await post('/redirect'))).toMatchObject({ method: 'GET', body: '' })
    expect(echo(await post('/redirect-307'))).toMatchObject({ method: 'POST', body: 'hi', headers: { authorization: 'Bearer t' } })
  })
  it('drops credentials for another origin', async () => {
    const result = await send({ url: `${base}/redirect-away`, auth: { type: 'apikey', name: 'X-Key', value: 'k', in: 'header' }, headers: [{ name: 'Cookie', value: 'c=1' }] })
    const { headers } = echo(result)
    expect(headers['x-key'] ?? headers.cookie).toBeUndefined()
    expect(headers.host).toBe(new URL(other).host)
  })
  it('stops at a loop or a file address', async () => {
    expect(await get('/loop')).toMatchObject({ ok: false, code: 'TOO_MANY_REDIRECTS' })
    expect(await get('/redirect-file')).toMatchObject({ ok: false, code: 'BAD_REDIRECT' })
  })
  it('can be turned off', async () => {
    service.settings.update({ followRedirects: false })
    expect(ok(await get('/redirect')).status).toBe(302)
    service.settings.update({ followRedirects: true })
  })
})

describe('failures name the stage', () => {
  it('connect, response and download', async () => {
    const spare = net.createServer()
    const port = await listen(spare)
    await new Promise((resolve) => spare.close(resolve))
    expect(await send({ url: `127.0.0.1:${port}` })).toMatchObject({ ok: false, stage: 'connect', code: 'ECONNREFUSED' })
    expect(await get('/drop')).toMatchObject({ ok: false, stage: 'response' })
    expect(await get('/half')).toMatchObject({ ok: false, stage: 'download' })
  })
  it('dns', async () => {
    expect(await send({ url: 'http://does-not-exist.invalid' })).toMatchObject({ ok: false, stage: 'dns' })
  })
  it('timeout and cancel', async () => {
    service.settings.update({ timeoutSeconds: 0.1 })
    expect(await get('/hang')).toMatchObject({ ok: false, stage: 'response', code: 'TIMEOUT' })
    service.settings.update({ timeoutSeconds: 60 })
    const waiting = get('/hang')
    setTimeout(() => service.cancel('s'), 50)
    expect(await waiting).toMatchObject({ ok: false, code: 'CANCELLED', historyId: null })
  })
  it('an illegal header', async () => {
    expect(await send({ url: base, headers: [{ name: 'bad name', value: 'x' }] })).toMatchObject({ ok: false, stage: 'prepare' })
  })
  it('an unknown certificate, until the host or certificate is trusted', async () => {
    const failed = await send({ url: secure })
    expect(failed).toMatchObject({ ok: false, stage: 'tls', host: new URL(secure).host })
    expect(failed).not.toMatchObject({ message: expect.stringContaining('Node.js') })
    service.settings.update({ insecureHosts: [new URL(secure).host] })
    expect(ok(await send({ url: secure })).status).toBe(200)
    service.settings.update({ insecureHosts: [], caFile: path.join(dir, 'cert.pem') })
    expect(ok(await send({ url: secure })).status).toBe(200)
    service.settings.update({ caFile: '' })
  })
})

describe('proxy', () => {
  it('sends http through it, tunnels https, and respects the bypass list', async () => {
    const seen: string[] = []
    const proxy = http.createServer((req, res) => {
      seen.push(`${req.method} ${req.url} ${req.headers['proxy-authorization']}`)
      res.end('from proxy')
    })
    proxy.on('connect', (req, client) => {
      seen.push(`CONNECT ${req.url}`)
      const [host, port] = req.url!.split(':')
      const upstream = net.connect(Number(port), host, () => {
        client.write('HTTP/1.1 200 OK\r\n\r\n')
        upstream.pipe(client).pipe(upstream)
      })
      upstream.on('error', () => client.destroy())
      client.on('error', () => upstream.destroy())
    })
    const port = await listen(proxy)
    const { host } = new URL(secure)
    service.settings.update({ proxy: `http://me:pw@127.0.0.1:${port}`, noProxy: '', insecureHosts: [host] })
    expect(ok(await send({ url: 'http://made-up.test/x' })).text).toBe('from proxy')
    expect(ok(await send({ url: secure })).status).toBe(200)
    expect(seen).toEqual([`GET http://made-up.test/x Basic ${Buffer.from('me:pw').toString('base64')}`, `CONNECT ${host}`])
    service.settings.update({ noProxy: '127.0.0.1' })
    expect(echo(await get('/echo')).url).toBe('/echo')
    expect(seen).toHaveLength(2)
    service.settings.update({ proxy: '', insecureHosts: [] })
  })
})

describe('history', () => {
  it('finds, reopens, prunes and clears', async () => {
    service.history.clear()
    const first = ok(await get('/gzip'))
    await get('/drop')
    expect(service.history.list('gzip 200').map((r) => r.id)).toEqual([first.historyId])
    expect(service.history.list('no reply')).toHaveLength(1)
    expect(service.history.list('100%')).toHaveLength(0)
    const { text: _text, ...expected } = first
    expect(service.historyEntry(first.historyId)!.result).toEqual(expected)
    service.history.prune(30, Date.now(), 0)
    expect(service.history.get(first.historyId)).toBeUndefined()
    expect(fs.existsSync(service.history.bodyFile(first.historyId))).toBe(false)
    service.history.prune(1, Date.now() + 2 * 86_400_000)
    expect(service.history.list('')).toEqual([])
  })
})

it('adds little time of its own', async () => {
  const times: number[] = []
  for (let i = 0; i < 30; i++) {
    const start = performance.now()
    ok(await get('/echo'))
    times.push(performance.now() - start)
  }
  expect(times.sort((a, b) => a - b)[15]).toBeLessThan(20)
})

it.each([
  ['localhost,127.0.0.1', 'http://localhost:80', true],
  ['.a.test', 'https://api.a.test', true],
  ['a.test', 'https://nota.test', false],
  ['*', 'https://x.test', true],
  ['', 'https://x.test', false]
])('bypass list %s for %s is %s', (list, url, expected) => {
  expect(bypassesProxy(new URL(url), list)).toBe(expected)
})
