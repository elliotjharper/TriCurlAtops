import fs from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import { isIP } from 'node:net'
import { performance } from 'node:perf_hooks'
import { Transform, type Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import tls from 'node:tls'
import zlib from 'node:zlib'
import type { BodyView, Sent, Stage, Timing } from '../shared/api'
import { openPayload, type Payload, type Prepared } from './prepare'

export const DISPLAY_LIMIT_BYTES = 5 * 1024 * 1024
const MAX_REDIRECTS = 10
const PREVIEW_CHARS = 100_000

export interface HttpOptions {
  timeoutSeconds: number
  followRedirects: boolean
  proxy: string
  noProxy: string
  caFile: string
  insecureHosts: string[]
  signal: AbortSignal
  /** Where the whole response body is written. */
  bodyFile: string
}

export interface HttpResponse {
  status: number
  statusText: string
  headers: [string, string][]
  redirects: { status: number; url: string }[]
  timing: Timing
  bodyBytes: number
  sent: Sent
}

export class HttpFailure extends Error {
  constructor(
    readonly stage: Stage,
    readonly code: string,
    message: string,
    readonly host: string,
    readonly sent: Sent
  ) {
    super(message)
  }
}

let systemCertificates: string[] | undefined
/** Joins the built-in, operating system and user-chosen certificates, so company roots work without setup. */
function trustedCertificates(caFile: string): string[] {
  systemCertificates ??= [...new Set([...tls.getCACertificates('default'), ...tls.getCACertificates('system')])]
  return caFile ? [...systemCertificates, fs.readFileSync(caFile, 'utf8')] : systemCertificates
}

/** Checks a host against a list such as "localhost,.example.com,10.0.0.1:8080". */
export function bypassesProxy(url: URL, noProxy: string): boolean {
  const host = url.hostname.toLowerCase()
  return noProxy
    .toLowerCase()
    .split(/[\s,]+/)
    .filter(Boolean)
    .some((entry) => {
      const name = entry.replace(/^\*?\./, '')
      return entry === '*' || entry === url.host || host === name || host.endsWith(`.${name}`)
    })
}

interface Hop {
  response: http.IncomingMessage
  marks: { start: number; dns: number; connect: number; tls: number; headers: number }
}

function sendOnce(
  url: URL,
  method: string,
  headers: [string, string][],
  payload: Payload | null,
  options: HttpOptions,
  setStage: (stage: Stage) => void
): Promise<Hop> {
  const secure = url.protocol === 'https:'
  const hostname = url.hostname.replace(/^\[|\]$/g, '')
  const proxyText = options.proxy && !options.proxy.includes('://') ? `http://${options.proxy}` : options.proxy
  const proxy = proxyText && !bypassesProxy(url, options.noProxy) ? new URL(proxyText) : null
  const agent = secure
    ? new https.Agent({
        proxyEnv: proxy ? { HTTPS_PROXY: proxy.href } : undefined,
        ca: trustedCertificates(options.caFile),
        rejectUnauthorized: !options.insecureHosts.includes(url.host)
      })
    : new http.Agent()
  // Plain HTTP goes to the proxy with the full address in the request line.
  // Node's own proxy support reads the host from headers that a flat list hides from it.
  const viaProxy = !secure && proxy
  const proxyLogin =
    viaProxy && proxy.username
      ? [['Proxy-Authorization', `Basic ${Buffer.from(`${decodeURIComponent(proxy.username)}:${decodeURIComponent(proxy.password)}`).toString('base64')}`]]
      : []

  return new Promise((resolve, reject) => {
    const start = performance.now()
    const marks = { start, dns: start, connect: start, tls: start, headers: start }
    const reached = (mark: 'dns' | 'connect' | 'tls', next: Stage) => (): void => {
      const now = performance.now()
      marks[mark] = now
      if (mark === 'dns') marks.connect = now
      if (mark !== 'tls') marks.tls = now
      setStage(next)
    }
    setStage(isIP(hostname) || proxy ? 'connect' : 'dns')

    const request = (secure ? https : http).request({
      agent,
      protocol: url.protocol,
      hostname: viaProxy ? viaProxy.hostname.replace(/^\[|\]$/g, '') : hostname,
      port: (viaProxy ? viaProxy.port : url.port) || undefined,
      path: viaProxy ? url.href : url.pathname + url.search,
      method,
      // A flat list keeps the order, spelling and repeats the user wrote.
      // Node adds no headers of its own to a list.
      headers: [...headers, ...proxyLogin].flat(),
      signal: options.signal
    })
    let timer: NodeJS.Timeout | undefined
    if (options.timeoutSeconds) {
      timer = setTimeout(() => {
        const error: NodeJS.ErrnoException = new Error(`No response arrived within ${options.timeoutSeconds} seconds.`)
        error.code = 'TIMEOUT'
        request.destroy(error)
      }, options.timeoutSeconds * 1000)
    }
    request.on('socket', (socket) => {
      if (!socket.connecting) {
        setStage('response')
        return
      }
      socket.once('lookup', (error: Error | null) => void (error || reached('dns', 'connect')()))
      socket.once('connect', reached('connect', secure ? 'tls' : 'response'))
      if (secure) socket.once('secureConnect', reached('tls', 'response'))
    })
    request.once('response', (response) => {
      clearTimeout(timer)
      marks.headers = performance.now()
      setStage('download')
      resolve({ response, marks })
    })
    request.on('error', (error) => {
      clearTimeout(timer)
      reject(error)
    })
    // A server may answer before it has read the whole body.
    // The answer is still wanted then, so upload errors only matter while there is no response.
    if (payload) pipeline(payload.open(), request).catch((error: Error) => request.destroy(error))
    else request.end()
  })
}

function decoder(encoding: string): Transform | null {
  switch (encoding.trim().toLowerCase()) {
    case 'gzip':
    case 'x-gzip':
      return zlib.createGunzip()
    case 'deflate':
      return zlib.createInflate()
    case 'br':
      return zlib.createBrotliDecompress()
    case 'zstd':
      return zlib.createZstdDecompress()
    default:
      return null
  }
}

const pairs = (raw: string[]): [string, string][] =>
  Array.from({ length: raw.length / 2 }, (_, i) => [raw[i * 2]!, raw[i * 2 + 1]!])

/**
 * Sends a prepared request, follows redirects, and writes the response body to a file.
 * Throws HttpFailure, naming the stage that broke, when no complete response arrives.
 */
export async function sendHttp(prepared: Prepared, options: HttpOptions): Promise<HttpResponse> {
  const began = performance.now()
  let url = prepared.target
  let method = prepared.method
  let headers = prepared.headers
  let payload = openPayload(prepared.body)
  let stage: Stage = 'connect'
  let sent: Sent = { method, url: url.href, headers, body: '' }
  const redirects: HttpResponse['redirects'] = []

  try {
    for (;;) {
      const has = (name: string): boolean => headers.some(([existing]) => existing.toLowerCase() === name)
      const wire: [string, string][] = has('host') ? [...headers] : [['Host', url.host], ...headers]
      if (!has('user-agent')) wire.push(['User-Agent', 'Tern'])
      if (!has('accept')) wire.push(['Accept', '*/*'])
      if (!has('accept-encoding')) wire.push(['Accept-Encoding', 'gzip, deflate, br, zstd'])
      if (payload?.contentType && !has('content-type')) wire.push(['Content-Type', payload.contentType])
      if (!has('content-length') && !has('transfer-encoding') && (payload || /^(POST|PUT|PATCH)$/.test(method))) {
        wire.push(['Content-Length', String(payload?.length ?? 0)])
      }
      if (!has('connection')) wire.push(['Connection', 'close'])
      sent = { method, url: url.href, headers: wire, body: payload?.preview.slice(0, PREVIEW_CHARS) ?? '' }

      const { response, marks } = await sendOnce(url, method, wire, payload, options, (next) => (stage = next))
      const status = response.statusCode!
      const location = response.headers.location
      if (options.followRedirects && location && [301, 302, 303, 307, 308].includes(status)) {
        response.destroy()
        redirects.push({ status, url: url.href })
        if (redirects.length > MAX_REDIRECTS) {
          throw Object.assign(new Error(`The server redirected more than ${MAX_REDIRECTS} times.`), { code: 'TOO_MANY_REDIRECTS' })
        }
        const next = URL.canParse(location, url) ? new URL(location, url) : null
        if (!next || !/^https?:$/.test(next.protocol)) {
          throw Object.assign(new Error(`The server redirected to "${location}", which is not a web address.`), { code: 'BAD_REDIRECT' })
        }
        next.hash = ''
        // Browsers and cURL turn a redirected POST into a GET, except for 307 and 308.
        if ((status === 303 && method !== 'HEAD') || (status < 303 && method === 'POST')) {
          method = 'GET'
          payload = null
          headers = headers.filter(([name]) => !/^content-/i.test(name))
        }
        headers = headers.filter(
          ([name]) => name.toLowerCase() !== 'host' && (next.origin === url.origin || !prepared.credentialHeaders.has(name.toLowerCase()))
        )
        url = next
        continue
      }

      let bodyBytes = 0
      const meter = new Transform({
        transform(chunk: Buffer, _encoding, done) {
          bodyBytes += chunk.length
          done(null, chunk)
        }
      })
      const bodyless = method === 'HEAD' || status === 204 || status === 304
      const decoders = bodyless
        ? []
        : (response.headers['content-encoding'] ?? '').split(',').reverse().map(decoder).filter((d) => d !== null)
      const streams: [Readable, ...Transform[]] = [response, ...decoders, meter]
      await pipeline([...streams, fs.createWriteStream(options.bodyFile)], { signal: options.signal })
      const end = performance.now()
      return {
        status,
        statusText: response.statusMessage || http.STATUS_CODES[status] || '',
        headers: pairs(response.rawHeaders),
        redirects,
        timing: {
          dns: marks.dns - marks.start,
          connect: marks.connect - marks.dns,
          tls: marks.tls - marks.connect,
          wait: marks.headers - marks.tls,
          download: end - marks.headers,
          total: end - began
        },
        bodyBytes,
        sent
      }
    }
  } catch (caught) {
    // Node reports a failed connection to several addresses as one error that holds the rest.
    const error = (caught instanceof AggregateError ? caught.errors[0] : caught) as NodeJS.ErrnoException
    const code = options.signal.aborted ? 'CANCELLED' : (error.code ?? 'UNKNOWN')
    if (/^ERR_(INVALID|HTTP_INVALID|UNESCAPED)/.test(code)) stage = 'prepare'
    // Node adds advice about its own command line, which Tern's user cannot follow.
    const message = (error.message || code).replace(/; if the root CA is installed locally.*$/s, '')
    throw new HttpFailure(stage, code, message, url.host, sent)
  }
}

/** Reads a saved body for display. Only the first part of a long text body is returned. */
export function viewBody(file: string, bytes: number, contentType: string): BodyView {
  if (!bytes) return { kind: 'empty' }
  const image = /^image\/[\w.+-]+/i.exec(contentType)?.[0]
  if (image && bytes <= DISPLAY_LIMIT_BYTES) {
    return { kind: 'image', dataUrl: `data:${image};base64,${fs.readFileSync(file).toString('base64')}` }
  }
  const buffer = Buffer.alloc(Math.min(bytes, DISPLAY_LIMIT_BYTES))
  const handle = fs.openSync(file, 'r')
  try {
    fs.readSync(handle, buffer, 0, buffer.length, 0)
  } finally {
    fs.closeSync(handle)
  }
  let charset = /charset="?([\w-]+)/i.exec(contentType)?.[1] ?? 'utf-8'
  try {
    new TextDecoder(charset)
  } catch {
    charset = 'utf-8'
  }
  if (!/utf-?16/i.test(charset) && buffer.subarray(0, 8000).includes(0)) return { kind: 'binary' }
  const truncated = bytes > buffer.length
  // Streaming mode drops a character that the limit cut in half.
  return { kind: 'text', text: new TextDecoder(charset).decode(buffer, { stream: truncated }), truncated }
}
