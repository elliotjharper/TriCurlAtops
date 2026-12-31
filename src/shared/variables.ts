import type { Variables } from './model'

const PATTERN = /\{\{\s*(\$?[\w.-]+)\s*\}\}/g

const GENERATED: Record<string, () => string> = {
  $uuid: () => crypto.randomUUID(),
  $timestamp: () => String(Math.floor(Date.now() / 1000)),
  $isoDate: () => new Date().toISOString()
}
export const GENERATED_NAMES = Object.keys(GENERATED)

/**
 * Replaces each {{name}} in the text, including names used inside other variables' values.
 * Unknown names stay in the text and are added to `missing`.
 * A variable that refers to itself counts as missing.
 */
export function resolve(text: string, variables: Variables, missing: Set<string>, open: string[] = []): string {
  return text.replace(PATTERN, (whole, name: string) => {
    if (Object.hasOwn(GENERATED, name)) return GENERATED[name]!()
    if (!Object.hasOwn(variables, name) || open.includes(name)) {
      missing.add(name)
      return whole
    }
    return resolve(variables[name]!, variables, missing, [...open, name])
  })
}
