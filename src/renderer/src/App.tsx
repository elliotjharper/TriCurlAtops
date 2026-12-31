import { useCallback, useEffect, useRef, useState, type MouseEvent, type PointerEvent } from 'react'
import type { Collection, RequestRow, SendResult } from '../../shared/api'
import { looksLikeCurl, parseCurl } from '../../shared/curl'
import type { Environments, FolderSettings, RequestDefinition, Settings } from '../../shared/model'
import { RequestEditor } from './RequestEditor'
import { ResponseView, Waiting, type ResponseActions } from './ResponseView'
import { dropSave, flushSaves, hasWaitingSaves, onSaveError, saveSoon } from './saver'
import { label, Sidebar } from './Sidebar'
import { Dialog, Menu, type MenuItem } from './ui'
import { Confirm, EnvironmentsView, FolderView, HistoryView, ImportDialog, Palette, PlaceDialog, SettingsView, type Command } from './views'

const { tern } = window

type View =
  | { kind: 'home' | 'environments' | 'history' | 'settings' }
  | { kind: 'request'; id: string; definition: RequestDefinition }
  | { kind: 'folder'; id: string; value: FolderSettings }

type Overlay =
  | { kind: 'palette' }
  | { kind: 'import' }
  | { kind: 'move'; row: RequestRow }
  | { kind: 'folder'; parent: string; rename?: string }
  | { kind: 'delete-folder'; id: string }
  | { kind: 'protected' }
  | { kind: 'conflict'; id: string; mine: RequestDefinition; disk: RequestDefinition; hash: string }

const blank = (): RequestDefinition => ({ name: '', method: 'GET', url: '', disabledParams: [], headers: [], auth: { type: 'inherit' }, body: { type: 'none' } })
const readable = (error: unknown): string => (error as Error).message.replace(/^Error invoking remote method '[^']+': (\w*Error: )?/, '')
const within = (id: string, folder: string): boolean => id === folder || id.startsWith(`${folder}/`)

export function App() {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [collection, setCollection] = useState<Collection | null>(null)
  const [view, setView] = useState<View>({ kind: 'home' })
  const [overlay, setOverlay] = useState<Overlay | null>(null)
  const [workspaceMenu, setWorkspaceMenu] = useState<{ x: number; y: number } | null>(null)
  const [results, setResults] = useState<Record<string, SendResult>>({})
  const [pending, setPending] = useState<Record<string, { sendId: string; at: number }>>({})
  const [notice, setNotice] = useState<{ text: string; bad: boolean } | null>(null)
  const [share, setShare] = useState(() => Number(localStorage.getItem('split')) || 50)
  const hashes = useRef(new Map<string, string>())
  const urlRef = useRef<HTMLInputElement>(null)
  const wantsUrl = useRef(false)

  const notify = useCallback((text: string, bad = false) => setNotice({ text, bad }), [])
  const run = useCallback(async <T,>(work: () => Promise<T>): Promise<T | undefined> => {
    try {
      return await work()
    } catch (error) {
      notify(readable(error), true)
      return undefined
    }
  }, [])

  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(() => setNotice(null), notice.bad ? 10_000 : 3000)
    return () => clearTimeout(timer)
  }, [notice])

  const path = collection?.path ?? ''
  const environmentId = settings?.activeEnvironment[path] ?? ''
  const environment = collection?.environments.environments.find((e) => e.id === environmentId)

  const change = useCallback((patch: Partial<Settings>) => run(async () => setSettings(await tern.updateSettings(patch))), [])

  const openRequest = (id: string, inCollection = path, known = settings): Promise<void> =>
    run(async () => {
      await flushSaves()
      const { definition, hash } = await tern.readRequest(id)
      hashes.current.set(id, hash)
      setView({ kind: 'request', id, definition })
      if (known) setSettings(await tern.updateSettings({ lastRequest: { ...known.lastRequest, [inCollection]: id } }))
    }).then(() => {})

  const enter = async (next: { settings: Settings; collection: Collection }): Promise<void> => {
    hashes.current.clear()
    setResults({})
    setSettings(next.settings)
    setCollection(next.collection)
    const { path: at, tree } = next.collection
    const last = next.settings.lastRequest[at]
    if (last && tree.requests.some(({ id }) => id === last)) await openRequest(last, at, next.settings)
    else setView({ kind: 'home' })
  }

  const booted = useRef(false)
  useEffect(() => {
    if (booted.current) return
    booted.current = true
    void run(async () => {
      const start = await tern.boot()
      if (start.notice) notify(start.notice, true)
      await enter(start)
    })
    onSaveError((error) => notify(`Not saved. ${readable(error)}`, true))
    window.onFlush(() => void flushSaves().finally(() => tern.flushed()))
  }, [])

  const reload = async (): Promise<Collection> => {
    const next = await tern.refresh()
    setCollection(next)
    return next
  }

  // Files may be edited elsewhere, so they are read again whenever the window is returned to.
  const viewRef = useRef(view)
  viewRef.current = view
  useEffect(() => {
    const onFocus = (): void => {
      if (!booted.current || hasWaitingSaves()) return
      void run(async () => {
        await flushSaves()
        const next = await tern.refresh()
        const current = viewRef.current
        if (hasWaitingSaves()) return
        setCollection(next)
        if (current.kind !== 'request') return
        if (!next.tree.requests.some(({ id }) => id === current.id)) {
          setView({ kind: 'home' })
          return
        }
        const { definition, hash } = await tern.readRequest(current.id)
        const now = viewRef.current
        if (hasWaitingSaves() || now.kind !== 'request' || now.id !== current.id || hash === hashes.current.get(current.id)) return
        hashes.current.set(current.id, hash)
        setView({ kind: 'request', id: current.id, definition })
        notify('This request changed on disk, so it was read again.')
      })
    }
    addEventListener('focus', onFocus)
    return () => removeEventListener('focus', onFocus)
  }, [])

  const editRequest = (id: string, definition: RequestDefinition): void => {
    setView({ kind: 'request', id, definition })
    const { name, method, url } = definition
    setCollection((old) => old && { ...old, tree: { ...old.tree, requests: old.tree.requests.map((r) => (r.id === id ? { ...r, name, method, url } : r)) } })
    saveSoon(`request:${id}`, async () => {
      const outcome = await tern.writeRequest(id, definition, hashes.current.get(id) ?? null)
      if (outcome.ok) hashes.current.set(id, outcome.hash)
      else setOverlay({ kind: 'conflict', id, mine: definition, disk: outcome.disk, hash: outcome.hash })
    })
  }

  const create = (folder: string, definition = blank()): Promise<unknown> =>
    run(async () => {
      await flushSaves()
      const unused = !definition.url && collection?.tree.requests.find((r) => r.folder === folder && !r.url && !r.name)
      const id = unused ? unused.id : await tern.createRequest(folder, definition)
      await reload()
      wantsUrl.current = !definition.url
      await openRequest(id)
    })

  useEffect(() => {
    if (wantsUrl.current && view.kind === 'request') {
      wantsUrl.current = false
      urlRef.current?.focus()
    }
  }, [view])

  const relocate = (id: string, folder: string, name: string): Promise<unknown> =>
    run(async () => {
      await flushSaves()
      const next = await tern.relocateRequest(id, folder, name)
      await reload()
      setResults(({ [id]: moved, ...rest }) => (moved ? { ...rest, [next]: moved } : rest))
      if (view.kind === 'request' && view.id === id) await openRequest(next)
    })

  const removeRequest = (id: string): Promise<unknown> =>
    run(async () => {
      dropSave(`request:${id}`)
      await flushSaves()
      await tern.removeItem(id)
      await reload()
      if (view.kind === 'request' && view.id === id) setView({ kind: 'home' })
      notify('Moved to the Recycle Bin')
    })

  const send = (confirmed = false): void => {
    if (view.kind !== 'request' || pending[view.id] || !view.definition.url.trim()) return
    const { id, definition } = view
    if (environment?.protected && !confirmed && !['GET', 'HEAD', 'OPTIONS'].includes(definition.method)) {
      setOverlay({ kind: 'protected' })
      return
    }
    const sendId = crypto.randomUUID()
    setPending((old) => ({ ...old, [id]: { sendId, at: Date.now() } }))
    void run(async () => {
      await flushSaves()
      const result = await tern.send(sendId, id, definition, environmentId)
      if (result.ok || result.code !== 'CANCELLED') setResults((old) => ({ ...old, [id]: result }))
    }).finally(() => setPending(({ [id]: _done, ...rest }) => rest))
  }
  const cancel = (): void => {
    const current = view.kind === 'request' && pending[view.id]
    if (current) void tern.cancel(current.sendId)
  }

  const show = (kind: 'environments' | 'history' | 'settings'): void => void run(async () => {
    await flushSaves()
    setView({ kind })
  })
  const openWorkspace = (folder: string | null): Promise<unknown> =>
    run(async () => {
      await flushSaves()
      await enter(await tern.openWorkspace(folder))
    })
  const pickWorkspace = (): Promise<unknown> =>
    run(async () => {
      await flushSaves()
      const next = await tern.pickWorkspace()
      if (next) await enter(next)
    })
  const activate = (id: string): Promise<unknown> => change({ activeEnvironment: { ...settings!.activeEnvironment, [path]: id } })

  const editEnvironments = (environments: Environments): void => {
    setCollection((old) => old && { ...old, environments })
    saveSoon('environments', async () => void (await tern.writeEnvironments(environments)))
  }
  const commitEnvironments = (environments: Environments): Promise<unknown> =>
    run(async () => {
      dropSave('environments')
      await flushSaves()
      const before = new Set(environments.environments.map((e) => e.id))
      const saved = await tern.writeEnvironments(environments)
      setCollection((old) => old && { ...old, environments: saved })
      const added = saved.environments.find((e) => !before.has(e.id))
      if (added && !environment) await activate(added.id)
    })

  const copyCurl = (id: string): Promise<unknown> =>
    run(async () => {
      await flushSaves()
      const { definition } = await tern.readRequest(id)
      const missing = await tern.copyCurl(id, definition, environmentId)
      notify(missing.length ? `Copied. ${missing.join(', ')} had no value.` : 'Copied as cURL')
    })

  const requestMenu = (row: RequestRow): MenuItem[] => [
    { label: 'Rename or move', run: () => setOverlay({ kind: 'move', row }) },
    {
      label: 'Duplicate',
      run: () => void run(async () => {
        await flushSaves()
        const { definition } = await tern.readRequest(row.id)
        await create(row.folder, { ...definition, name: definition.name && `${definition.name} copy` })
      })
    },
    { label: 'Copy as cURL', run: () => void copyCurl(row.id) },
    { label: 'Delete', danger: true, run: () => void removeRequest(row.id) }
  ]
  const folderMenu = (id: string): MenuItem[] => [
    ...(id ? [{ label: 'New request here', run: () => void create(id) }] : []),
    { label: 'New folder', run: () => setOverlay({ kind: 'folder', parent: id }) },
    { label: 'Shared auth and headers', run: () => void run(async () => (await flushSaves(), setView({ kind: 'folder', id, value: await tern.readFolder(id) }))) },
    ...(id
      ? [
          { label: 'Rename', run: () => setOverlay({ kind: 'folder', parent: '', rename: id }) },
          { label: 'Delete', danger: true, run: () => setOverlay({ kind: 'delete-folder', id }) }
        ]
      : [])
  ]

  const keys = (event: KeyboardEvent): void => {
    if (overlay || workspaceMenu) return
    if (event.key === 'Escape') cancel()
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return
    const action = {
      Enter: () => send(),
      n: () => void create(''),
      k: () => setOverlay({ kind: 'palette' }),
      l: () => urlRef.current?.select(),
      e: () => show('environments'),
      h: () => show('history'),
      ',': () => show('settings')
    }[event.key]
    if (!action) return
    event.preventDefault()
    event.stopPropagation()
    action()
  }
  // With no request open, pasting a URL or a cURL command starts one.
  const paste = (event: ClipboardEvent): void => {
    if (view.kind !== 'home' || overlay || (event.target as Element).closest?.('input, textarea')) return
    const text = event.clipboardData?.getData('text').trim() ?? ''
    if (looksLikeCurl(text)) {
      void run(async () => {
        const { definition, warnings } = parseCurl(text)
        await create('', definition)
        if (warnings.length) notify(`Not converted: ${warnings.join(', ')}`)
      })
    } else if (/^\S+[.:/]\S+$/.test(text)) void create('', { ...blank(), url: text })
  }
  const pasteRef = useRef(paste)
  pasteRef.current = paste
  useEffect(() => {
    const listener = (event: ClipboardEvent): void => pasteRef.current(event)
    addEventListener('paste', listener)
    return () => removeEventListener('paste', listener)
  }, [])

  const keysRef = useRef(keys)
  keysRef.current = keys
  useEffect(() => {
    const listener = (event: KeyboardEvent): void => keysRef.current(event)
    // Capture runs before the editor, which has its own use for some of these keys.
    addEventListener('keydown', listener, true)
    return () => removeEventListener('keydown', listener, true)
  }, [])

  if (!settings || !collection) return <div className="app">{notice && <div className="toast bad" role="alert">{notice.text}</div>}</div>

  const { tree, environments } = collection
  const responseActions: ResponseActions = {
    notify,
    settings,
    openEnvironments: () => show('environments'),
    openSettings: () => show('settings'),
    changeSettings: async (patch) => void (await change(patch)),
    retry: () => send(true)
  }
  const commands: Command[] = [
    ...tree.requests.map((r) => ({ title: label(r), hint: `${r.method} ${r.folder.replaceAll('/', ' / ')}`, run: () => void openRequest(r.id) })),
    { title: 'New request', hint: 'Ctrl+N', run: () => void create('') },
    { title: 'New folder', hint: '', run: () => setOverlay({ kind: 'folder', parent: '' }) },
    { title: 'Import cURL or OpenAPI', hint: '', run: () => setOverlay({ kind: 'import' }) },
    ...(view.kind === 'request' ? [{ title: 'Copy this request as cURL', hint: '', run: () => void copyCurl(view.id) }] : []),
    { title: 'Variables and environments', hint: 'Ctrl+E', run: () => show('environments') },
    { title: 'History', hint: 'Ctrl+H', run: () => show('history') },
    { title: 'Settings', hint: 'Ctrl+,', run: () => show('settings') },
    { title: 'Use no environment', hint: 'Environment', run: () => void activate('') },
    ...environments.environments.map((e) => ({ title: `Use ${e.name}`, hint: 'Environment', run: () => void activate(e.id) })),
    { title: 'Open or create a workspace', hint: '', run: () => void pickWorkspace() },
    ...(collection.isWorkspace ? [{ title: 'Go to My requests', hint: 'Built-in collection', run: () => void openWorkspace(null) }] : [])
  ]

  const drag = (event: PointerEvent<HTMLDivElement>): void => {
    const bar = event.currentTarget
    const { left, width } = bar.parentElement!.getBoundingClientRect()
    bar.setPointerCapture(event.pointerId)
    let latest = share
    bar.onpointermove = (move) => setShare((latest = Math.min(75, Math.max(25, ((move.clientX - left) / width) * 100))))
    bar.onpointerup = () => {
      bar.onpointermove = null
      localStorage.setItem('split', String(latest))
    }
  }

  const waiting = view.kind === 'request' ? pending[view.id] : undefined
  const result = view.kind === 'request' ? results[view.id] : undefined
  const row = view.kind === 'request' ? tree.requests.find((r) => r.id === view.id) : undefined

  return (
    <div className="app">
      <header>
        <b className="brand">Tern</b>
        <button
          type="button"
          aria-haspopup="menu"
          onClick={(event: MouseEvent<HTMLButtonElement>) => {
            const box = event.currentTarget.getBoundingClientRect()
            setWorkspaceMenu({ x: box.left, y: box.bottom + 4 })
          }}
        >
          {collection.name} <span aria-hidden="true">▾</span>
        </button>
        <span className="grow" />
        <button type="button" title="Ctrl+K" onClick={() => setOverlay({ kind: 'palette' })}>Go to…</button>
        <button type="button" title="Ctrl+H" aria-pressed={view.kind === 'history'} onClick={() => show('history')}>History</button>
        <button type="button" title="Ctrl+E" aria-pressed={view.kind === 'environments'} onClick={() => show('environments')}>Variables</button>
        <button type="button" title="Ctrl+," aria-pressed={view.kind === 'settings'} onClick={() => show('settings')}>Settings</button>
        <select aria-label="Environment" className={environment?.protected ? 'env guarded' : 'env'} value={environment ? environmentId : ''} onChange={(e) => void activate(e.target.value)}>
          <option value="">No environment</option>
          {environments.environments.map((e) => <option key={e.id} value={e.id}>{e.name}{e.protected ? ' (protected)' : ''}</option>)}
        </select>
      </header>
      <div className="body">
        <Sidebar
          tree={tree}
          selected={view.kind === 'request' ? view.id : null}
          busy={new Set(Object.keys(pending))}
          actions={{
            open: (id) => void openRequest(id),
            create: (folder) => void create(folder),
            importAny: () => setOverlay({ kind: 'import' }),
            move: (id, folder) => {
              const moved = tree.requests.find((r) => r.id === id)
              if (moved && moved.folder !== folder) void relocate(id, folder, moved.name)
            },
            requestMenu,
            folderMenu,
            reveal: (id, message) => notify(`${id}: ${message}`, true)
          }}
        />
        {view.kind === 'request' && row && (
          <main className="work">
            <div className="title">
              {row.folder && <span className="quiet">{row.folder.replaceAll('/', ' / ')} /</span>}
              <input aria-label="Request name" placeholder={label({ ...view.definition, name: '' })} value={view.definition.name} onChange={(e) => editRequest(view.id, { ...view.definition, name: e.target.value })} />
            </div>
            <div className="panes" style={{ gridTemplateColumns: `${share}fr 5px ${100 - share}fr` }}>
              <RequestEditor
                key={view.id}
                definition={view.definition}
                onChange={(definition) => editRequest(view.id, definition)}
                environments={environments}
                environment={environment}
                sending={!!waiting}
                urlRef={urlRef}
                send={() => send()}
                cancel={cancel}
                openEnvironments={() => show('environments')}
                pasteCurl={(text) => {
                  try {
                    const { definition, warnings } = parseCurl(text)
                    editRequest(view.id, { ...view.definition, ...definition, name: view.definition.name })
                    if (warnings.length) notify(`Not converted: ${warnings.join(', ')}`)
                  } catch (error) {
                    notify(readable(error), true)
                  }
                }}
              />
              <div className="splitter" role="separator" aria-orientation="vertical" onPointerDown={drag} onDoubleClick={() => (setShare(50), localStorage.removeItem('split'))} />
              <section className="response" aria-label="Response">
                {waiting ? (
                  <Waiting since={waiting.at} />
                ) : result ? (
                  <ResponseView key={view.id} result={result} actions={responseActions} />
                ) : (
                  <div className="empty"><h2>No response yet</h2><p className="quiet">Press Ctrl+Enter to send.</p></div>
                )}
              </section>
            </div>
          </main>
        )}
        {view.kind === 'home' && (
          <main className="home">
            <h1>Send a request</h1>
            <p>Start with a URL, or paste a cURL command. Everything you type is saved on this computer as you go.</p>
            <div className="row">
              <button type="button" className="primary" onClick={() => void create('')}>New request</button>
              <button type="button" onClick={() => setOverlay({ kind: 'import' })}>Import</button>
            </div>
            <p className="quiet">Ctrl+N new request, Ctrl+K go to anything</p>
          </main>
        )}
        {view.kind === 'environments' && (
          <EnvironmentsView value={environments} active={environment ? environmentId : ''} activate={(id) => void activate(id)} edit={editEnvironments} commit={(next) => void commitEnvironments(next)} />
        )}
        {view.kind === 'folder' && (
          <FolderView
            key={view.id}
            id={view.id}
            value={view.value}
            edit={(value) => {
              setView({ ...view, value })
              saveSoon(`folder:${view.id}`, () => tern.writeFolder(view.id, value))
            }}
          />
        )}
        {view.kind === 'history' && (
          <HistoryView
            actions={responseActions}
            run={run}
            environment={environmentId}
            exists={(id) => tree.requests.some((r) => r.id === id)}
            goTo={(id) => void openRequest(id)}
            restore={(definition) => void create('', definition)}
          />
        )}
        {view.kind === 'settings' && (
          <SettingsView settings={settings} change={(patch) => void change(patch)} forget={(folder) => void run(async () => setSettings(await tern.forgetWorkspace(folder)))} />
        )}
      </div>

      {workspaceMenu && (
        <Menu
          at={workspaceMenu}
          close={() => setWorkspaceMenu(null)}
          items={[
            { label: 'My requests', run: () => void openWorkspace(null) },
            ...settings.recentWorkspaces.map((folder) => ({ label: folder, run: () => void openWorkspace(folder) })),
            { label: 'Open or create a workspace…', run: () => void pickWorkspace() }
          ]}
        />
      )}
      {overlay?.kind === 'palette' && <Palette commands={commands} close={() => setOverlay(null)} />}
      {overlay?.kind === 'import' && (
        <ImportDialog
          initial=""
          run={run}
          close={() => setOverlay(null)}
          create={(definition) => void create('', definition)}
          apply={(plan) => void run(async () => {
            setCollection(await tern.applyImport(plan))
            notify(`Imported ${plan.requests.length} requests`)
          })}
        />
      )}
      {overlay?.kind === 'move' && (
        <PlaceDialog
          title="Rename or move"
          name={overlay.row.name}
          folder={overlay.row.folder}
          folders={tree.folders}
          action="Save"
          run={(name, folder) => void relocate(overlay.row.id, folder, name)}
          close={() => setOverlay(null)}
        />
      )}
      {overlay?.kind === 'folder' && (
        <PlaceDialog
          title={overlay.rename ? 'Rename folder' : 'New folder'}
          name={overlay.rename?.split('/').pop() ?? ''}
          action={overlay.rename ? 'Rename' : 'Create'}
          close={() => setOverlay(null)}
          run={(name) => void run(async () => {
            await flushSaves()
            const { rename, parent } = overlay
            if (!rename) {
              await tern.createFolder(parent, name)
              await reload()
              return
            }
            const next = await tern.renameFolder(rename, name)
            await reload()
            if (view.kind === 'request' && within(view.id, rename)) await openRequest(next + view.id.slice(rename.length))
            else if (view.kind === 'folder' && within(view.id, rename)) setView({ kind: 'home' })
          })}
        />
      )}
      {overlay?.kind === 'delete-folder' && (
        <Confirm
          title={`Delete ${overlay.id}?`}
          text={`The folder and its ${tree.requests.filter((r) => within(r.folder, overlay.id)).length} requests go to the Recycle Bin.`}
          action="Delete folder"
          close={() => setOverlay(null)}
          run={() => void run(async () => {
            await flushSaves()
            await tern.removeItem(overlay.id)
            await reload()
            if ((view.kind === 'request' || view.kind === 'folder') && within(view.id, overlay.id)) setView({ kind: 'home' })
          })}
        />
      )}
      {overlay?.kind === 'protected' && view.kind === 'request' && (
        <Confirm
          title={`Send to ${environment?.name}?`}
          text={`${environment?.name} is protected, and this ${view.definition.method} may change something there.`}
          action={`Send ${view.definition.method}`}
          run={() => send(true)}
          close={() => setOverlay(null)}
        />
      )}
      {overlay?.kind === 'conflict' && (
        <Dialog title="This request also changed on disk" close={() => {}}>
          <h2>This request also changed on disk</h2>
          <p>Another program changed <code>{overlay.id}</code> while you were editing it.</p>
          <div className="row end">
            <button
              type="button"
              onClick={() => {
                dropSave(`request:${overlay.id}`)
                hashes.current.set(overlay.id, overlay.hash)
                if (view.kind === 'request' && view.id === overlay.id) setView({ ...view, definition: overlay.disk })
                setOverlay(null)
                void run(reload)
              }}
            >
              Use the version on disk
            </button>
            <button
              type="button"
              className="primary"
              onClick={() => void run(async () => {
                setOverlay(null)
                hashes.current.set(overlay.id, (await tern.writeRequest(overlay.id, overlay.mine, null)).hash)
              })}
            >
              Keep mine
            </button>
          </div>
        </Dialog>
      )}
      {notice && (
        <div className={notice.bad ? 'toast bad' : 'toast'} role={notice.bad ? 'alert' : 'status'}>
          {notice.text}
          {notice.bad && <button type="button" className="icon" aria-label="Dismiss" onClick={() => setNotice(null)}>×</button>}
        </div>
      )}
    </div>
  )
}
