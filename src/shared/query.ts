import type { Pair } from './model'

export interface QueryRow extends Pair {
  raw: string
}

function split(url: string): { before: string; query: string | null; hash: string } {
  const hashAt = url.indexOf('#')
  const hash = hashAt < 0 ? '' : url.slice(hashAt)
  const rest = hashAt < 0 ? url : url.slice(0, hashAt)
  const at = rest.indexOf('?')
  return at < 0 ? { before: rest, query: null, hash } : { before: rest.slice(0, at), query: rest.slice(at + 1), hash }
}

function decode(text: string): string {
  try {
    return decodeURIComponent(text.replaceAll('+', ' '))
  } catch {
    return text
  }
}

/** Encodes text for a query string and leaves {{variables}} readable. */
export function encodeQueryPart(text: string): string {
  return text
    .split(/(\{\{[^{}]*\}\})/)
    .map((part, index) => (index % 2 ? part : encodeURIComponent(part)))
    .join('')
}

export function readQuery(url: string): QueryRow[] {
  const { query } = split(url)
  if (!query) return []
  return query.split('&').map((raw) => {
    const at = raw.indexOf('=')
    return at < 0
      ? { name: decode(raw), value: '', raw }
      : { name: decode(raw.slice(0, at)), value: decode(raw.slice(at + 1)), raw }
  })
}

/** Puts the rows back into the URL. Rows with `raw` keep their original spelling. */
export function writeQuery(url: string, rows: (Pair & { raw?: string })[]): string {
  const { before, hash } = split(url)
  const query = rows
    .map((row) => row.raw ?? (row.name || row.value ? `${encodeQueryPart(row.name)}=${encodeQueryPart(row.value)}` : ''))
    .join('&')
  return before + (query ? `?${query}` : '') + hash
}
