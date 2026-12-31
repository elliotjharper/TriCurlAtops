import type { Body, Pair, RequestDefinition } from './model'

function tokenize(command: string): string[] {
  const text = command.replace(/(\\|\^|`)\r?\n/g, ' ')
  const tokens: string[] = []
  let current = ''
  let started = false
  let i = 0
  while (i < text.length) {
    const c = text[i]!
    if (/\s/.test(c)) {
      if (started) tokens.push(current)
      current = ''
      started = false
      i++
    } else if (c === "'" || (c === '$' && text[i + 1] === "'")) {
      const escapes = c === '$'
      i += escapes ? 2 : 1
      started = true
      while (i < text.length && text[i] !== "'") {
        if (escapes && text[i] === '\\') {
          const unicode = /^\\u([0-9a-fA-F]{4})|^\\x([0-9a-fA-F]{2})/.exec(text.slice(i, i + 6))
          if (unicode) {
            current += String.fromCharCode(parseInt(unicode[1] ?? unicode[2]!, 16))
            i += unicode[0].length
          } else {
            const next = text[i + 1] ?? ''
            current += ({ n: '\n', r: '\r', t: '\t' } as Record<string, string>)[next] ?? next
            i += 2
          }
        } else current += text[i++]
      }
      i++
    } else if (c === '"') {
      i++
      started = true
      while (i < text.length && text[i] !== '"') {
        if (text[i] === '\\' && /["\\$`]/.test(text[i + 1] ?? '')) i++
        current += text[i++]
      }
      i++
    } else {
      if (c === '\\') i++
      current += text[i++] ?? ''
      started = true
    }
  }
  if (started) tokens.push(current)
  return tokens
}

const WITH_VALUE: Record<string, string> = {
  '-X': 'method', '--request': 'method', '-H': 'header', '--header': 'header',
  '-d': 'data', '--data': 'data', '--data-ascii': 'data', '--data-raw': 'raw', '--data-binary': 'binary',
  '--data-urlencode': 'urlencode', '--json': 'json', '-F': 'form', '--form': 'form', '--form-string': 'formString',
  '-u': 'user', '--user': 'user', '-b': 'cookie', '--cookie': 'cookie', '-A': 'agent', '--user-agent': 'agent',
  '-e': 'referer', '--referer': 'referer', '--url': 'url', '-T': 'upload', '--upload-file': 'upload',
  '--oauth2-bearer': 'bearer'
}
// These options change how cURL prints or connects, so dropping them loses nothing from the request.
const HARMLESS = new Set([
  '-s', '--silent', '-S', '--show-error', '-v', '--verbose', '-i', '--include', '-L', '--location', '--compressed',
  '-f', '--fail', '-#', '--progress-bar', '-g', '--globoff', '-N', '--no-buffer', '-k', '--insecure', '--http1.1', '--http2'
])
const DROPPED_WITH_VALUE = new Set([
  '-o', '--output', '-w', '--write-out', '-m', '--max-time', '--connect-timeout', '--limit-rate', '--retry', '-x',
  '--proxy', '--cacert', '--cert', '--key', '-E', '-c', '--cookie-jar', '--resolve', '--max-redirs', '-D', '--dump-header', '-K', '--config'
])

export function looksLikeCurl(text: string): boolean {
  return /^\s*(\$\s+)?curl(\.exe)?\s/i.test(text)
}

/** Turns a cURL command into a request, listing every option that has no equivalent. */
export function parseCurl(command: string): { definition: RequestDefinition; warnings: string[] } {
  const tokens = tokenize(command.trim().replace(/^\$\s+/, ''))
  if (!/^curl(\.exe)?$/i.test(tokens[0] ?? '')) throw new Error('This does not start with curl.')
  const warnings: string[] = []
  const headers: Pair[] = []
  const form: { name: string; value: string; file?: boolean }[] = []
  const data: string[] = []
  let method = ''
  let url = ''
  let file = ''
  let asQuery = false
  let isJson = false
  let auth: RequestDefinition['auth'] = { type: 'none' }

  const args: string[] = []
  for (const token of tokens.slice(1)) {
    // Short options can be joined, as in -sSL or -XPOST.
    if (/^-[A-Za-z#]./.test(token) && !token.startsWith('--')) {
      let rest = token.slice(1)
      while (rest) {
        const flag = `-${rest[0]}`
        rest = rest.slice(1)
        args.push(flag)
        if (rest && (WITH_VALUE[flag] || DROPPED_WITH_VALUE.has(flag))) {
          args.push(rest)
          rest = ''
        }
      }
    } else args.push(token)
  }

  for (let i = 0; i < args.length; i++) {
    let arg = args[i]!
    const equals = arg.startsWith('--') ? arg.indexOf('=') : -1
    if (equals > 0) {
      args.splice(i + 1, 0, arg.slice(equals + 1))
      arg = arg.slice(0, equals)
    }
    const kind = WITH_VALUE[arg]
    if (!kind) {
      if (arg === '-I' || arg === '--head') method ||= 'HEAD'
      else if (arg === '-G' || arg === '--get') asQuery = true
      else if (DROPPED_WITH_VALUE.has(arg)) warnings.push(`${arg} ${args[++i] ?? ''}`.trim())
      else if (HARMLESS.has(arg)) continue
      else if (arg.startsWith('-') && arg !== '-') warnings.push(arg)
      else if (url) warnings.push(`Extra URL: ${arg}`)
      else url = arg
      continue
    }
    const value = args[++i]
    if (value === undefined) throw new Error(`${arg} needs a value.`)
    const colon = value.indexOf(':')
    const equalsAt = value.indexOf('=')
    if (kind === 'method') method = value.toUpperCase()
    else if (kind === 'url') url = value
    else if (kind === 'header') {
      if (colon > 0) headers.push({ name: value.slice(0, colon).trim(), value: value.slice(colon + 1).trim() })
      else warnings.push(`${arg} ${value}`)
    } else if (kind === 'user') {
      auth = { type: 'basic', username: colon < 0 ? value : value.slice(0, colon), password: colon < 0 ? '' : value.slice(colon + 1) }
    } else if (kind === 'bearer') auth = { type: 'bearer', token: value }
    else if (kind === 'cookie') {
      if (value.includes('=')) headers.push({ name: 'Cookie', value })
      else warnings.push(`${arg} ${value}`)
    } else if (kind === 'agent') headers.push({ name: 'User-Agent', value })
    else if (kind === 'referer') headers.push({ name: 'Referer', value })
    else if (kind === 'upload') {
      file = value
      method ||= 'PUT'
    } else if (kind === 'form' || kind === 'formString') {
      const text = value.slice(equalsAt + 1)
      const isFile = kind === 'form' && text.startsWith('@')
      form.push({
        name: value.slice(0, Math.max(equalsAt, 0)),
        value: isFile ? text.slice(1).replace(/;type=.*$/, '') : text,
        ...(isFile && { file: true })
      })
    } else if (kind === 'urlencode') {
      data.push(equalsAt < 0 ? encodeURIComponent(value) : `${value.slice(0, equalsAt)}${equalsAt ? '=' : ''}${encodeURIComponent(value.slice(equalsAt + 1))}`)
    } else if (kind !== 'raw' && value.startsWith('@')) {
      file = value.slice(1)
    } else {
      if (kind === 'json') isJson = true
      data.push(value)
    }
  }
  if (!url) throw new Error('This command has no URL.')

  const typeOf = (): string => headers.find((h) => h.name.toLowerCase() === 'content-type')?.value.toLowerCase() ?? ''
  if (asQuery && data.length) {
    url += (url.includes('?') ? '&' : '?') + data.join('&')
    data.length = 0
  }
  let body: Body = { type: 'none' }
  if (form.length) body = { type: 'multipart', fields: form }
  else if (file) body = { type: 'file', path: file }
  else if (data.length) {
    const text = isJson ? data.join('') : data.join('&')
    if (isJson || typeOf().includes('json')) body = { type: 'json', text }
    else if (!typeOf() || typeOf().includes('x-www-form-urlencoded')) {
      // Only a real form becomes a form, because the pairs are encoded again when sent.
      const plain = /^[^=&\s{[<]+=[^&\s]*(&[^=&\s]+=[^&\s]*)*$/.test(text)
      body = plain
        ? { type: 'form', fields: [...new URLSearchParams(text)].map(([name, value]) => ({ name, value })) }
        : { type: 'text', text }
      if (!plain && !typeOf()) headers.push({ name: 'Content-Type', value: 'application/x-www-form-urlencoded' })
    } else body = { type: 'text', text }
  }

  const bearer = headers.findIndex((h) => h.name.toLowerCase() === 'authorization' && /^bearer /i.test(h.value))
  if (bearer >= 0 && auth.type === 'none') auth = { type: 'bearer', token: headers.splice(bearer, 1)[0]!.value.slice(7).trim() }
  return {
    definition: { name: '', method: method || (body.type === 'none' ? 'GET' : 'POST'), url, disabledParams: [], headers, auth, body },
    warnings
  }
}

const quote = (text: string): string => (/^[\w./:@%+=,-]+$/.test(text) ? text : `'${text.replaceAll("'", `'\\''`)}'`)

export interface CurlInput {
  method: string
  url: string
  headers: [string, string][]
  body: { type: 'none' } | { type: 'text'; text: string } | { type: 'file'; path: string } | { type: 'multipart'; fields: { name: string; value: string; file?: boolean }[] }
}

export function toCurl({ method, url, headers, body }: CurlInput): string {
  const parts = [`curl ${method === 'HEAD' ? '--head' : `-X ${method}`} ${quote(url)}`]
  for (const [name, value] of headers) parts.push(`-H ${quote(`${name}: ${value}`)}`)
  if (body.type === 'text') parts.push(`--data-raw ${quote(body.text)}`)
  if (body.type === 'file') parts.push(`--data-binary ${quote(`@${body.path}`)}`)
  if (body.type === 'multipart') {
    for (const f of body.fields) parts.push(f.file ? `-F ${quote(`${f.name}=@${f.value}`)}` : `--form-string ${quote(`${f.name}=${f.value}`)}`)
  }
  return parts.join(' \\\n  ')
}
