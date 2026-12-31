import { useState, type DragEvent, type MouseEvent } from 'react'
import type { RequestRow, Tree } from '../../shared/api'
import { Menu, type MenuItem } from './ui'

/** Names a request for display. An unnamed one is shown by its address. */
export function label({ name, url }: { name: string; url: string }): string {
  if (name) return name
  const path = url.replace(/^([a-z]+:\/\/)?[^/?#]*/i, '').replace(/[?#].*$/, '')
  return (path === '/' ? '' : path) || url || 'New request'
}

const stored = (): string[] => {
  try {
    return JSON.parse(localStorage.getItem('closed') ?? '[]') as string[]
  } catch {
    return []
  }
}

export interface SidebarActions {
  open: (id: string) => void
  create: (folder: string) => void
  importAny: () => void
  move: (id: string, folder: string) => void
  requestMenu: (row: RequestRow) => MenuItem[]
  folderMenu: (id: string) => MenuItem[]
  reveal: (id: string, message: string) => void
}

export function Sidebar({ tree, selected, busy, actions }: { tree: Tree; selected: string | null; busy: ReadonlySet<string>; actions: SidebarActions }) {
  const [search, setSearch] = useState('')
  const [closed, setClosed] = useState(() => new Set(stored()))
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null)
  const [target, setTarget] = useState<string | null>(null)

  const toggle = (id: string): void => {
    const next = new Set(closed)
    if (!next.delete(id)) next.add(id)
    setClosed(next)
    localStorage.setItem('closed', JSON.stringify([...next]))
  }
  const openMenu = (event: MouseEvent, items: MenuItem[]): void => {
    event.preventDefault()
    event.stopPropagation()
    setMenu({ x: event.clientX, y: event.clientY, items })
  }
  const dropOn = (folder: string) => ({
    onDragOver: (event: DragEvent) => {
      if (!event.dataTransfer.types.includes('application/x-tern-request')) return
      event.preventDefault()
      event.stopPropagation()
      setTarget(folder)
    },
    onDragLeave: () => setTarget(null),
    onDrop: (event: DragEvent) => {
      event.preventDefault()
      event.stopPropagation()
      setTarget(null)
      actions.move(event.dataTransfer.getData('application/x-tern-request'), folder)
    }
  })

  const row = (request: RequestRow, depth: number) => (
    <li key={request.id} className={request.id === selected ? 'row-item selected' : 'row-item'} onContextMenu={(e) => openMenu(e, actions.requestMenu(request))}>
      <button
        type="button"
        className="name"
        aria-current={request.id === selected ? 'page' : undefined}
        style={{ paddingLeft: 12 + depth * 14 }}
        draggable
        onDragStart={(event) => event.dataTransfer.setData('application/x-tern-request', request.id)}
        onClick={() => actions.open(request.id)}
      >
        <span className={`method ${request.method}`}>{request.method === 'DELETE' ? 'DEL' : request.method === 'OPTIONS' ? 'OPT' : request.method}</span>
        <span className="text">{label(request)}</span>
        {busy.has(request.id) && <span className="quiet">…</span>}
      </button>
      <button type="button" className="icon more" aria-label={`More for ${label(request)}`} onClick={(e) => openMenu(e, actions.requestMenu(request))}>⋯</button>
    </li>
  )

  const level = (parent: string, depth: number) => (
    <>
      {tree.folders
        .filter((id) => (id.includes('/') ? id.slice(0, id.lastIndexOf('/')) : '') === parent)
        .map((id) => (
          <li key={id} className={target === id ? 'drop' : ''} {...dropOn(id)}>
            <div className="row-item" onContextMenu={(e) => openMenu(e, actions.folderMenu(id))}>
              <button type="button" className="name folder" aria-expanded={!closed.has(id)} style={{ paddingLeft: 12 + depth * 14 }} onClick={() => toggle(id)}>
                <span className="arrow" aria-hidden="true">{closed.has(id) ? '▸' : '▾'}</span>
                <span className="text">{id.split('/').pop()}</span>
              </button>
              <button type="button" className="icon more" aria-label={`More for folder ${id}`} onClick={(e) => openMenu(e, actions.folderMenu(id))}>⋯</button>
            </div>
            {!closed.has(id) && <ul>{level(id, depth + 1)}</ul>}
          </li>
        ))}
      {tree.requests.filter((request) => request.folder === parent).map((request) => row(request, depth))}
    </>
  )

  const words = search.toLowerCase().split(/\s+/).filter(Boolean)
  const found = tree.requests.filter((r) => words.every((word) => `${r.method} ${r.name} ${r.url} ${r.folder}`.toLowerCase().includes(word)))

  return (
    <nav className="sidebar" aria-label="Requests">
      <div className="row tight">
        <button type="button" className="grow" title="Ctrl+N" onClick={() => actions.create('')}>New request</button>
        <button type="button" onClick={actions.importAny}>Import</button>
        <button type="button" className="icon" aria-label="Collection options" onClick={(e) => openMenu(e, actions.folderMenu(''))}>⋯</button>
      </div>
      <input type="search" aria-label="Filter requests" placeholder="Filter" value={search} onChange={(e) => setSearch(e.target.value)} />
      <ul className={target === '' ? 'tree drop' : 'tree'} {...dropOn('')}>
        {words.length ? found.map((request) => row(request, 0)) : level('', 0)}
        {tree.problems.map(({ id, message }) => (
          <li key={id}>
            <button type="button" className="name problem" title={message} onClick={() => actions.reveal(id, message)}>
              <span className="text">Cannot read {id}</span>
            </button>
          </li>
        ))}
        {words.length > 0 && !found.length && <li className="quiet pad">No request matches.</li>}
      </ul>
      {menu && <Menu at={menu} items={menu.items} close={() => setMenu(null)} />}
    </nav>
  )
}
