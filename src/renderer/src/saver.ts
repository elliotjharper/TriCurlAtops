const DELAY_MS = 300

const waiting = new Map<string, { timer: number; save: () => Promise<void> }>()
let chain: Promise<void> = Promise.resolve()
let onError: (error: Error) => void = () => {}

export const onSaveError = (listener: (error: Error) => void): void => void (onError = listener)

function start(key: string): void {
  const entry = waiting.get(key)
  if (!entry) return
  clearTimeout(entry.timer)
  waiting.delete(key)
  // Saves run one at a time, because each needs the file hash that the one before it returned.
  chain = chain.then(entry.save).catch((error: Error) => onError(error))
}

/** Saves shortly after the last edit. A newer save with the same key replaces one that is still waiting. */
export function saveSoon(key: string, save: () => Promise<void>): void {
  clearTimeout(waiting.get(key)?.timer)
  waiting.set(key, { save, timer: window.setTimeout(() => start(key), DELAY_MS) })
}

/** Finishes every waiting save. Call it before reading, moving or sending anything that may have been edited. */
export async function flushSaves(): Promise<void> {
  for (const key of [...waiting.keys()]) start(key)
  await chain
}

export function dropSave(key: string): void {
  clearTimeout(waiting.get(key)?.timer)
  waiting.delete(key)
}

export const hasWaitingSaves = (): boolean => waiting.size > 0
