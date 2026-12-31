import { useEffect, useRef, type ReactNode } from 'react'
import type { Auth, MultipartField, Pair } from '../../shared/model'

export interface MenuItem {
  label: string
  run: () => void
  danger?: boolean
}

export function Menu({ at, items, close }: { at: { x: number; y: number }; items: MenuItem[]; close: () => void }) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const element = box.current!
    const { width, height } = element.getBoundingClientRect()
    element.style.left = `${Math.max(4, Math.min(at.x, innerWidth - width - 4))}px`
    element.style.top = `${Math.max(4, Math.min(at.y, innerHeight - height - 4))}px`
    element.querySelector('button')?.focus()
    const outside = (event: PointerEvent): void => {
      if (!element.contains(event.target as Node)) close()
    }
    addEventListener('pointerdown', outside)
    addEventListener('blur', close)
    return () => {
      removeEventListener('pointerdown', outside)
      removeEventListener('blur', close)
    }
  }, [at])
  return (
    <div
      ref={box}
      className="menu"
      role="menu"
      onKeyDown={(event) => {
        if (event.key === 'Escape' || event.key === 'Tab') close()
        const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
        if (!step) return
        event.preventDefault()
        const buttons = [...box.current!.querySelectorAll('button')]
        buttons.at((buttons.indexOf(document.activeElement as HTMLButtonElement) + step) % buttons.length)?.focus()
      }}
    >
      {items.map((item) => (
        <button key={item.label} type="button" role="menuitem" className={item.danger ? 'danger' : ''} onClick={() => (close(), item.run())}>
          {item.label}
        </button>
      ))}
    </div>
  )
}

export function Dialog({ title, close, children, className = '' }: { title: string; close: () => void; children: ReactNode; className?: string }) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = ref.current!
    if (!dialog.open) dialog.showModal()
    return () => dialog.close()
  }, [])
  return (
    <dialog
      ref={ref}
      aria-label={title}
      className={className}
      onCancel={(event) => {
        event.preventDefault()
        close()
      }}
      onPointerDown={(event) => event.target === ref.current && close()}
    >
      <div className="dialog-body">{children}</div>
    </dialog>
  )
}

export function Tabs<T extends string>({ names, active, pick, extra }: { names: readonly T[]; active: T; pick: (name: T) => void; extra?: Partial<Record<T, ReactNode>> }) {
  return (
    <div className="tabs" role="tablist">
      {names.map((name) => (
        <button key={name} type="button" role="tab" aria-selected={name === active} onClick={() => pick(name)}>
          {name}
          {extra?.[name] ? <span className="count">{extra[name]}</span> : null}
        </button>
      ))}
    </div>
  )
}

type Row = Pair & Partial<MultipartField>

/** An editable list of names and values. The empty last row becomes a real row when typed in. */
export function PairTable({ kind, rows, onChange, files = false }: { kind: string; rows: Row[]; onChange: (rows: Row[]) => void; files?: boolean }) {
  const set = (index: number, patch: Partial<Row>): void => {
    onChange(index === rows.length ? [...rows, { name: '', value: '', ...patch }] : rows.map((row, i) => (i === index ? { ...row, ...patch } : row)))
  }
  return (
    <div className="pairs" role="group" aria-label={`${kind}s`}>
      {[...rows, { name: '', value: '' } as Row].map((row, index) => {
        const real = index < rows.length
        const label = `${kind} ${index + 1}`
        return (
          <div key={index} className={row.enabled === false ? 'pair off' : 'pair'}>
            <input
              type="checkbox"
              aria-label={`Use ${label}`}
              checked={real && row.enabled !== false}
              disabled={!real}
              onChange={(e) => set(index, { enabled: e.target.checked ? undefined : false })}
            />
            <input aria-label={`${label} name`} placeholder={real ? '' : 'Name'} spellCheck={false} value={row.name} onChange={(e) => set(index, { name: e.target.value })} />
            <input
              aria-label={`${label} value`}
              placeholder={row.file ? 'File path' : real ? '' : 'Value'}
              spellCheck={false}
              value={row.value}
              onChange={(e) => set(index, { value: e.target.value })}
            />
            {files && (
              <button
                type="button"
                onClick={async () => {
                  if (row.file) return set(index, { file: undefined, value: '' })
                  const path = await window.tern.pickFile()
                  if (path) set(index, { file: true, value: path })
                }}
              >
                {row.file ? 'Use text' : 'File…'}
              </button>
            )}
            <button type="button" className="icon" aria-label={`Remove ${label}`} disabled={!real} onClick={() => onChange(rows.filter((_, i) => i !== index))}>
              ×
            </button>
          </div>
        )
      })}
    </div>
  )
}

const AUTH_NAMES: Record<Auth['type'], string> = {
  inherit: 'From the folder',
  none: 'None',
  basic: 'Username and password',
  bearer: 'Bearer token',
  apikey: 'API key'
}
const EMPTY_AUTH: Record<Auth['type'], Auth> = {
  inherit: { type: 'inherit' },
  none: { type: 'none' },
  basic: { type: 'basic', username: '', password: '' },
  bearer: { type: 'bearer', token: '' },
  apikey: { type: 'apikey', name: '', value: '', in: 'header' }
}

export function AuthEditor({ auth, onChange, isRoot = false }: { auth: Auth; onChange: (auth: Auth) => void; isRoot?: boolean }) {
  const field = (label: string, value: string, set: (value: string) => void) => (
    <label className="field">
      {label}
      <input spellCheck={false} value={value} onChange={(e) => set(e.target.value)} />
    </label>
  )
  const types = (Object.keys(AUTH_NAMES) as Auth['type'][]).filter((type) => !isRoot || type !== 'inherit')
  return (
    <div className="stack">
      <label className="field">
        Type
        <select value={isRoot && auth.type === 'inherit' ? 'none' : auth.type} onChange={(e) => onChange(EMPTY_AUTH[e.target.value as Auth['type']])}>
          {types.map((type) => (
            <option key={type} value={type}>
              {AUTH_NAMES[type]}
            </option>
          ))}
        </select>
      </label>
      {auth.type === 'basic' && field('Username', auth.username, (username) => onChange({ ...auth, username }))}
      {auth.type === 'basic' && field('Password', auth.password, (password) => onChange({ ...auth, password }))}
      {auth.type === 'bearer' && field('Token', auth.token, (token) => onChange({ ...auth, token }))}
      {auth.type === 'apikey' && field('Name', auth.name, (name) => onChange({ ...auth, name }))}
      {auth.type === 'apikey' && field('Value', auth.value, (value) => onChange({ ...auth, value }))}
      {auth.type === 'apikey' && (
        <label className="field">
          Send in
          <select value={auth.in} onChange={(e) => onChange({ ...auth, in: e.target.value as 'header' | 'query' })}>
            <option value="header">Header</option>
            <option value="query">Query string</option>
          </select>
        </label>
      )}
      {auth.type === 'inherit' && <p className="quiet">Uses the auth set on the nearest folder that has one.</p>}
    </div>
  )
}
