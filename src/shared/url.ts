const HAS_SCHEME = /^[a-z][a-z0-9+.-]*:\/\//i
const IS_LOCAL = /^(localhost|127\.0\.0\.1|\[::1\])(?=[:/?#]|$)/i

/**
 * Turns what the user typed into a full HTTP address.
 * A missing scheme becomes http for this machine and https for everything else.
 * Throws when the text is not a usable HTTP address.
 */
export function toHttpUrl(typed: string): URL {
  const text = typed.trim()
  const full = HAS_SCHEME.test(text) ? text : `${IS_LOCAL.test(text) ? 'http' : 'https'}://${text}`
  if (!URL.canParse(full)) throw new Error(`"${text}" is not a valid URL.`)
  const url = new URL(full)
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new Error(`Tern can only send to http and https, not ${url.protocol.slice(0, -1)}.`)
  }
  return url
}
