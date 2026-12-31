import { randomBytes } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { Readable } from 'node:stream'
import type { CurlInput } from '../shared/curl'
import type { Auth, Pair, RequestDefinition, Variables } from '../shared/model'
import { encodeQueryPart } from '../shared/query'
import { toHttpUrl } from '../shared/url'
import { resolve } from '../shared/variables'

export class PrepareError extends Error {
  constructor(
    message: string,
    readonly missing: string[] = []
  ) {
    super(message)
  }
}

export interface Prepared extends CurlInput {
  target: URL
  /** Lower-case names of headers that must not follow a redirect to another origin. */
  credentialHeaders: Set<string>
}

const isOn = (pair: Pair): boolean => pair.enabled !== false && pair.name !== ''

/**
 * Works out exactly what to send.
 * Headers on the request win over headers from its folders, and any written header wins over one that Tern adds.
 */
export function prepare(
  definition: RequestDefinition,
  inherited: { headers: Pair[]; auth: Auth },
  variables: Variables
): Prepared {
  const missing = new Set<string>()
  const fill = (text: string): string => resolve(text, variables, missing)

  const own = definition.headers.filter(isOn).map((h): [string, string] => [fill(h.name).trim(), fill(h.value).trim()])
  const ownNames = new Set(own.map(([name]) => name.toLowerCase()))
  const headers = inherited.headers
    .map((h): [string, string] => [fill(h.name).trim(), fill(h.value).trim()])
    .filter(([name]) => !ownNames.has(name.toLowerCase()))
    .concat(own)
  const has = (name: string): boolean => headers.some(([existing]) => existing.toLowerCase() === name.toLowerCase())
  const add = (name: string, value: string): void => void (has(name) || headers.push([name, value]))

  let url = fill(definition.url)
  const credentialHeaders = new Set(['authorization', 'cookie', 'proxy-authorization'])
  const auth = definition.auth.type === 'inherit' ? inherited.auth : definition.auth
  if (auth.type === 'basic') {
    add('Authorization', `Basic ${Buffer.from(`${fill(auth.username)}:${fill(auth.password)}`).toString('base64')}`)
  } else if (auth.type === 'bearer') {
    add('Authorization', `Bearer ${fill(auth.token)}`)
  } else if (auth.type === 'apikey' && auth.name) {
    const name = fill(auth.name)
    if (auth.in === 'header') {
      add(name, fill(auth.value))
      credentialHeaders.add(name.toLowerCase())
    } else {
      const [before, ...hash] = url.split('#')
      url = `${before}${before!.includes('?') ? '&' : '?'}${encodeQueryPart(name)}=${encodeQueryPart(fill(auth.value))}${hash.length ? `#${hash.join('#')}` : ''}`
    }
  }

  let body: CurlInput['body'] = { type: 'none' }
  const source = definition.body
  if (source.type === 'json' || source.type === 'text') {
    if (source.text) {
      body = { type: 'text', text: fill(source.text) }
      add('Content-Type', source.type === 'json' ? 'application/json' : 'text/plain; charset=utf-8')
    }
  } else if (source.type === 'form') {
    const fields = new URLSearchParams(source.fields.filter(isOn).map((f) => [fill(f.name), fill(f.value)]))
    body = { type: 'text', text: fields.toString() }
    add('Content-Type', 'application/x-www-form-urlencoded')
  } else if (source.type === 'multipart') {
    body = { type: 'multipart', fields: source.fields.filter(isOn).map((f) => ({ name: fill(f.name), value: fill(f.value), file: f.file })) }
  } else if (source.type === 'file') {
    if (!source.path) throw new PrepareError('Choose the file to send as the body.')
    body = { type: 'file', path: fill(source.path) }
    add('Content-Type', 'application/octet-stream')
  }

  if (missing.size) {
    const names = [...missing]
    throw new PrepareError(names.length === 1 ? `${names[0]} has no value.` : `${names.join(', ')} have no value.`, names)
  }
  if (!url.trim()) throw new PrepareError('Enter a URL to send to.')
  let target: URL
  try {
    target = toHttpUrl(url)
  } catch (error) {
    throw new PrepareError((error as Error).message)
  }
  if (target.username || target.password) {
    const decode = (text: string): string => decodeURIComponent(text)
    add('Authorization', `Basic ${Buffer.from(`${decode(target.username)}:${decode(target.password)}`).toString('base64')}`)
    target.username = ''
    target.password = ''
  }
  target.hash = ''
  return { method: definition.method, url: target.href, target, headers, body, credentialHeaders }
}

export interface Payload {
  length: number
  contentType?: string
  preview: string
  /** Opens a fresh stream each time, because a redirect may send the body again. */
  open(): Readable
}

function fileSize(file: string): number {
  const stats = fs.statSync(file, { throwIfNoEntry: false })
  if (!stats?.isFile()) throw new PrepareError(`The file ${file} was not found.`)
  return stats.size
}

export function openPayload(body: CurlInput['body']): Payload | null {
  if (body.type === 'none') return null
  if (body.type === 'text') {
    const bytes = Buffer.from(body.text)
    return { length: bytes.length, preview: body.text, open: () => Readable.from([bytes], { objectMode: false }) }
  }
  if (body.type === 'file') {
    const { path: file } = body
    return { length: fileSize(file), preview: `Contents of ${file}`, open: () => fs.createReadStream(file) }
  }
  const boundary = `----tern${randomBytes(12).toString('hex')}`
  const escape = (text: string): string => text.replaceAll('"', '%22').replaceAll('\r', '%0D').replaceAll('\n', '%0A')
  const parts: (Buffer | { file: string; size: number })[] = []
  let preview = ''
  const text = (chunk: string): void => {
    parts.push(Buffer.from(chunk))
    preview += chunk
  }
  for (const field of body.fields) {
    text(`--${boundary}\r\nContent-Disposition: form-data; name="${escape(field.name)}"`)
    if (field.file) {
      text(`; filename="${escape(path.basename(field.value))}"\r\nContent-Type: application/octet-stream\r\n\r\n`)
      parts.push({ file: field.value, size: fileSize(field.value) })
      preview += `(contents of ${field.value})`
    } else text(`\r\n\r\n${field.value}`)
    text('\r\n')
  }
  text(`--${boundary}--\r\n`)
  return {
    length: parts.reduce((sum, part) => sum + (Buffer.isBuffer(part) ? part.length : part.size), 0),
    contentType: `multipart/form-data; boundary=${boundary}`,
    preview,
    open: () =>
      Readable.from(
        (async function* () {
          for (const part of parts) {
            if (Buffer.isBuffer(part)) yield part
            else yield* fs.createReadStream(part.file)
          }
        })(),
        { objectMode: false }
      )
  }
}
