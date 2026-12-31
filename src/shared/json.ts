/**
 * Indents JSON without changing any value, or returns null when the text is not JSON.
 * It works on the text itself because JSON.parse would round large numbers and drop repeated keys.
 */
export function formatJson(text: string): string | null {
  try {
    JSON.parse(text)
  } catch {
    return null
  }
  const out: string[] = []
  let depth = 0
  const newline = (): string => '\n' + '  '.repeat(depth)
  const tokens = /"(?:[^"\\]|\\.)*"|[{}[\],:]|[^\s{}[\],:"]+/g
  let previous = ''
  for (let match = tokens.exec(text); match; match = tokens.exec(text)) {
    const token = match[0]
    if (token === '}' || token === ']') {
      depth--
      if (previous !== '{' && previous !== '[') out.push(newline())
      out.push(token)
    } else {
      if (previous === '{' || previous === '[') out.push(newline())
      out.push(token)
      if (token === '{' || token === '[') depth++
      else if (token === ',') out.push(newline())
      else if (token === ':') out.push(' ')
    }
    previous = token
  }
  return out.join('')
}
