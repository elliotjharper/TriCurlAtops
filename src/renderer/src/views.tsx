import { useEffect, useMemo, useState } from 'react'
import type { HistoryRow, SendResult, TernApi } from '../../shared/api'
import { looksLikeCurl, parseCurl } from '../../shared/curl'
import type { Environments, FolderSettings, ImportPlan, RequestDefinition, Settings } from '../../shared/model'
import { GENERATED_NAMES } from '../../shared/variables'
import { ResponseView, time, type ResponseActions } from './ResponseView'
import { label } from './Sidebar'
import { AuthEditor, Dialog, PairTable } from './ui'

interface EnvironmentsProps {
  value: Environments
  active: string
  activate: (id: string) => void
  /** Saves shortly after typing stops. */
  edit: (value: Environments) => void
  /** Saves now, because adding or removing an environment changes ids. */
  commit: (value: Environments) => void
}

export function EnvironmentsView({ value, active, activate, edit, commit }: EnvironmentsProps) {
  const { shared, environments } = value
  const [draft, setDraft] = useState('')
  const [name, setName] = useState('')
  const [removing, setRemoving] = useState<string | null>(null)
  const names = useMemo(() => [...new Set([shared, ...environments.map((e) => e.variables)].flatMap(Object.keys))].sort(), [value])

  const withValue = (variables: Record<string, string>, key: string, text: string): Record<string, string> => {
    const { [key]: _old, ...rest } = variables
    return text === '' ? rest : { ...rest, [key]: text }
  }
  const setShared = (key: string, text: string): void => edit({ ...value, shared: { ...shared, [key]: text } })
  const setCell = (id: string, key: string, text: string): void =>
    edit({ ...value, environments: environments.map((e) => (e.id === id ? { ...e, variables: withValue(e.variables, key, text) } : e)) })
  const patch = (id: string, change: Partial<Environments['environments'][number]>): void =>
    edit({ ...value, environments: environments.map((e) => (e.id === id ? { ...e, ...change } : e)) })
  const removeVariable = (key: string): void =>
    edit({ shared: withValue(shared, key, ''), environments: environments.map((e) => ({ ...e, variables: withValue(e.variables, key, '') })) })

  return (
    <main className="page">
      <h1>Variables and environments</h1>
      <p className="quiet">
        Write <code>{'{{name}}'}</code> anywhere in a request. An environment’s value wins over the shared one. Built in: {GENERATED_NAMES.map((n) => <code key={n}>{`{{${n}}}`} </code>)}
      </p>
      <div className="scroll">
        <table className="grid">
          <thead>
            <tr>
              <th scope="col">Variable</th>
              <th scope="col">Shared</th>
              {environments.map((e) => (
                <th scope="col" key={e.id}>
                  <input aria-label="Environment name" value={e.name} onChange={(event) => patch(e.id, { name: event.target.value })} />
                  <div className="row tight">
                    <label className="check"><input type="radio" name="active" checked={active === e.id} onChange={() => activate(e.id)} /> Active</label>
                    <label className="check" title="Ask before sending anything but GET, HEAD and OPTIONS">
                      <input type="checkbox" checked={e.protected} onChange={(event) => patch(e.id, { protected: event.target.checked })} /> Protected
                    </label>
                    <button type="button" className="icon" aria-label={`Remove ${e.name}`} onClick={() => setRemoving(e.id)}>×</button>
                  </div>
                </th>
              ))}
              <th />
            </tr>
          </thead>
          <tbody>
            {names.map((key) => (
              <tr key={key}>
                <th scope="row"><code>{key}</code></th>
                <td><input aria-label={`${key}, shared`} spellCheck={false} value={shared[key] ?? ''} onChange={(e) => setShared(key, e.target.value)} /></td>
                {environments.map((e) => (
                  <td key={e.id}>
                    <input aria-label={`${key}, ${e.name}`} spellCheck={false} placeholder={shared[key] || 'Not set'} value={e.variables[key] ?? ''} onChange={(event) => setCell(e.id, key, event.target.value)} />
                  </td>
                ))}
                <td><button type="button" className="icon" aria-label={`Remove ${key}`} onClick={() => removeVariable(key)}>×</button></td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="row">
        <form
          className="row"
          onSubmit={(event) => {
            event.preventDefault()
            const key = draft.trim()
            if (/^[\w.-]+$/.test(key) && !names.includes(key)) setShared(key, '')
            setDraft('')
          }}
        >
          <input aria-label="New variable name" placeholder="New variable" pattern="[\w.\-]+" title="Letters, numbers, dots, dashes and underscores" value={draft} onChange={(e) => setDraft(e.target.value)} />
          <button disabled={!draft.trim()}>Add variable</button>
        </form>
        <form
          className="row"
          onSubmit={(event) => {
            event.preventDefault()
            commit({ ...value, environments: [...environments, { id: '', name: name.trim(), protected: false, variables: {} }] })
            setName('')
          }}
        >
          <input aria-label="New environment name" placeholder="New environment" value={name} onChange={(e) => setName(e.target.value)} />
          <button disabled={!name.trim()}>Add environment</button>
        </form>
      </div>
      {removing && (
        <Confirm
          title={`Remove ${environments.find((e) => e.id === removing)?.name}?`}
          text="Its file goes to the Recycle Bin."
          action="Remove"
          run={() => commit({ ...value, environments: environments.filter((e) => e.id !== removing) })}
          close={() => setRemoving(null)}
        />
      )}
    </main>
  )
}

export function FolderView({ id, value, edit }: { id: string; value: FolderSettings; edit: (value: FolderSettings) => void }) {
  return (
    <main className="page">
      <h1>{id ? id.split('/').pop() : 'Whole collection'}</h1>
      <p className="quiet">Every request {id ? 'in this folder' : ''} uses these, unless it sets its own.</p>
      <h2>Auth</h2>
      <AuthEditor isRoot={!id} auth={value.auth} onChange={(auth) => edit({ ...value, auth })} />
      <h2>Headers</h2>
      <PairTable kind="Header" rows={value.headers} onChange={(headers) => edit({ ...value, headers })} />
    </main>
  )
}

interface HistoryProps {
  actions: ResponseActions
  run: <T>(work: () => Promise<T>) => Promise<T | undefined>
  environment: string
  exists: (id: string) => boolean
  goTo: (id: string) => void
  restore: (definition: RequestDefinition) => void
}

export function HistoryView({ actions, run, environment, exists, goTo, restore }: HistoryProps) {
  const [search, setSearch] = useState('')
  const [rows, setRows] = useState<HistoryRow[] | null>(null)
  const [entry, setEntry] = useState<Awaited<ReturnType<TernApi['historyEntry']>>>(null)
  const [clearing, setClearing] = useState(false)
  const [sending, setSending] = useState(false)

  useEffect(() => {
    let stale = false
    void run(async () => {
      const found = await window.tern.history(search)
      if (!stale) setRows(found)
    })
    return () => void (stale = true)
  }, [search, entry])

  const day = (at: number): string => new Date(at).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })
  const resend = async (): Promise<void> => {
    if (!entry) return
    setSending(true)
    const result = await run(() => window.tern.send(crypto.randomUUID(), entry.requestId, entry.definition, environment))
    setSending(false)
    if (result) setEntry({ ...entry, result: result as SendResult })
  }
  const shown = entry?.result.historyId

  return (
    <main className="split">
      <section className="history" aria-label="History">
        <div className="row">
          <input type="search" className="grow" aria-label="Search history" placeholder="Search by URL, status or environment" value={search} onChange={(e) => setSearch(e.target.value)} />
          <button type="button" disabled={!rows?.length} onClick={() => setClearing(true)}>Clear</button>
        </div>
        <ul>
          {rows?.map((row, index) => (
            <li key={row.id}>
              {(index === 0 || day(rows[index - 1]!.at) !== day(row.at)) && <h3>{day(row.at)}</h3>}
              <button type="button" className={row.id === shown ? 'entry selected' : 'entry'} onClick={() => run(async () => setEntry(await window.tern.historyEntry(row.id)))}>
                <span className="quiet">{new Date(row.at).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}</span>
                <span className={`method ${row.method}`}>{row.method}</span>
                <span className="text">{row.url}</span>
                <b className={row.status === null || row.status >= 400 ? 'problem' : ''}>{row.status ?? 'No reply'}</b>
                <span className="quiet">{row.ms === null ? '' : time(row.ms)}</span>
                <span className="quiet">{row.environment}</span>
              </button>
            </li>
          ))}
        </ul>
        {rows?.length === 0 && <div className="empty"><p className="quiet">{search ? 'Nothing matches.' : 'Requests you send are listed here.'}</p></div>}
      </section>
      <section className="response" aria-label="History entry">
        {entry ? (
          <>
            <div className="row bar">
              <button type="button" className="primary" disabled={sending} onClick={resend}>{sending ? 'Sending…' : 'Resend'}</button>
              {entry.requestId && exists(entry.requestId) && <button type="button" onClick={() => goTo(entry.requestId!)}>Go to request</button>}
              <button type="button" onClick={() => restore(entry.definition)}>Copy to a new request</button>
            </div>
            <ResponseView key={shown} result={entry.result} actions={{ ...actions, retry: () => void resend() }} />
          </>
        ) : (
          <div className="empty"><p className="quiet">Choose an entry to see what was sent and what came back.</p></div>
        )}
      </section>
      {clearing && (
        <Confirm
          title="Clear all history?"
          text="This removes every stored request and response. Saved requests are not affected."
          action="Clear history"
          run={() => run(async () => {
            await window.tern.clearHistory()
            setEntry(null)
            setRows([])
          })}
          close={() => setClearing(false)}
        />
      )}
    </main>
  )
}

export function SettingsView({ settings, change, forget }: { settings: Settings; change: (patch: Partial<Settings>) => void; forget: (path: string) => void }) {
  return (
    <main className="page">
      <h1>Settings</h1>
      <h2>Sending</h2>
      <div className="stack">
        <label className="field">
          Wait for a response, in seconds
          <input type="number" min={0} max={3600} defaultValue={settings.timeoutSeconds} onChange={(e) => e.target.validity.valid && e.target.value !== '' && change({ timeoutSeconds: Number(e.target.value) })} />
          <small>Zero waits for ever.</small>
        </label>
        <label className="check"><input type="checkbox" checked={settings.followRedirects} onChange={(e) => change({ followRedirects: e.target.checked })} /> Follow redirects</label>
        <label className="field">Proxy<input spellCheck={false} placeholder="http://proxy.example.com:8080" value={settings.proxy} onChange={(e) => change({ proxy: e.target.value.trim() })} /></label>
        <label className="field">Hosts that skip the proxy<input spellCheck={false} value={settings.noProxy} onChange={(e) => change({ noProxy: e.target.value })} /></label>
      </div>
      <h2>Certificates</h2>
      <p className="quiet">Tern already trusts every certificate that this computer trusts.</p>
      <div className="row">
        <span>Extra CA certificate: {settings.caFile ? <code>{settings.caFile}</code> : 'none'}</span>
        <button
          type="button"
          onClick={async () => {
            const caFile = await window.tern.pickFile()
            if (caFile) change({ caFile })
          }}
        >
          Choose…
        </button>
        {settings.caFile && <button type="button" onClick={() => change({ caFile: '' })}>Remove</button>}
      </div>
      {settings.insecureHosts.length > 0 && <p>Certificates are not checked for:</p>}
      {settings.insecureHosts.map((host) => (
        <div className="row" key={host}>
          <code>{host}</code>
          <button type="button" onClick={() => change({ insecureHosts: settings.insecureHosts.filter((other) => other !== host) })}>Check again</button>
        </div>
      ))}
      <h2>App</h2>
      <div className="stack">
        <label className="field">
          Theme
          <select value={settings.theme} onChange={(e) => change({ theme: e.target.value as Settings['theme'] })}>
            <option value="system">Same as Windows</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
        </label>
        <label className="field">
          Keep history, in days
          <input type="number" min={1} max={3650} defaultValue={settings.historyDays} onChange={(e) => e.target.validity.valid && e.target.value !== '' && change({ historyDays: Number(e.target.value) })} />
          <small>Older entries are removed when Tern starts.</small>
        </label>
      </div>
      {settings.recentWorkspaces.length > 0 && <h2>Recent workspaces</h2>}
      {settings.recentWorkspaces.map((path) => (
        <div className="row" key={path}>
          <code>{path}</code>
          <button type="button" disabled={path === settings.workspace} onClick={() => forget(path)}>Remove from list</button>
        </div>
      ))}
    </main>
  )
}

export function Confirm({ title, text, action, run, close }: { title: string; text: string; action: string; run: () => void; close: () => void }) {
  return (
    <Dialog title={title} close={close}>
      <h2>{title}</h2>
      <p>{text}</p>
      <div className="row end">
        <button type="button" onClick={close}>Cancel</button>
        <button type="button" className="primary" autoFocus onClick={() => (close(), run())}>{action}</button>
      </div>
    </Dialog>
  )
}

export function PlaceDialog({ title, name, folder, folders, action, run, close }: { title: string; name: string; folder?: string; folders?: string[]; action: string; run: (name: string, folder: string) => void; close: () => void }) {
  const [text, setText] = useState(name)
  const [place, setPlace] = useState(folder ?? '')
  return (
    <Dialog title={title} close={close}>
      <form
        className="stack"
        onSubmit={(event) => {
          event.preventDefault()
          close()
          run(text.trim(), place)
        }}
      >
        <h2>{title}</h2>
        <label className="field">Name<input autoFocus value={text} onChange={(e) => setText(e.target.value)} onFocus={(e) => e.target.select()} /></label>
        {folders && (
          <label className="field">
            Folder
            <select value={place} onChange={(e) => setPlace(e.target.value)}>
              <option value="">Top level</option>
              {folders.map((id) => <option key={id} value={id}>{id.replaceAll('/', ' / ')}</option>)}
            </select>
          </label>
        )}
        <div className="row end">
          <button type="button" onClick={close}>Cancel</button>
          <button className="primary" disabled={!folders && !text.trim()}>{action}</button>
        </div>
      </form>
    </Dialog>
  )
}

export function ImportDialog({ initial, create, apply, run, close }: { initial: string; create: (definition: RequestDefinition) => void; apply: (plan: ImportPlan) => void; run: HistoryProps['run']; close: () => void }) {
  const [text, setText] = useState(initial)
  const [plan, setPlan] = useState<ImportPlan | null>(null)
  const parsed = useMemo(() => {
    if (!text.trim()) return null
    try {
      return { ...parseCurl(text), error: '' }
    } catch (error) {
      return { definition: null, warnings: [], error: looksLikeCurl(text) ? (error as Error).message : 'Paste a command that starts with curl.' }
    }
  }, [text])
  const warnings = plan?.warnings ?? parsed?.warnings ?? []
  return (
    <Dialog title="Import" close={close} className="wide">
      <h2>{plan ? plan.title : 'Import'}</h2>
      {!plan && (
        <>
          <label className="field">
            cURL command
            <textarea autoFocus rows={8} spellCheck={false} value={text} onChange={(e) => setText(e.target.value)} />
          </label>
          <div className="row">
            <span>or</span>
            <button type="button" onClick={() => run(async () => setPlan(await window.tern.planOpenApi()))}>Choose an OpenAPI 3 file</button>
          </div>
        </>
      )}
      {parsed?.error && !plan && <p className="problem">{parsed.error}</p>}
      {parsed?.definition && !plan && <p>Creates <b>{parsed.definition.method}</b> <code>{parsed.definition.url}</code></p>}
      {plan && (
        <>
          <p>Creates {plan.requests.length} {plan.requests.length === 1 ? 'request' : 'requests'} in a new folder. Variables that already have a value keep it.</p>
          <ul className="plan">
            {plan.requests.map(({ definition, folder }, index) => (
              <li key={index}><span className={`method ${definition.method}`}>{definition.method}</span> {folder && `${folder} / `}{label(definition)}</li>
            ))}
          </ul>
        </>
      )}
      {warnings.length > 0 && (
        <div>
          <b className="problem">Not converted</b>
          <ul className="plan">{warnings.map((warning) => <li key={warning}>{warning}</li>)}</ul>
        </div>
      )}
      <div className="row end">
        <button type="button" onClick={close}>Cancel</button>
        <button
          type="button"
          className="primary"
          disabled={!plan && !parsed?.definition}
          onClick={() => {
            close()
            if (plan) apply(plan)
            else create(parsed!.definition!)
          }}
        >
          Import
        </button>
      </div>
    </Dialog>
  )
}

export interface Command {
  title: string
  hint: string
  run: () => void
}

export function Palette({ commands, close }: { commands: Command[]; close: () => void }) {
  const [search, setSearch] = useState('')
  const [index, setIndex] = useState(0)
  const words = search.toLowerCase().split(/\s+/).filter(Boolean)
  const found = commands.filter((c) => words.every((word) => `${c.title} ${c.hint}`.toLowerCase().includes(word))).slice(0, 50)
  const choose = (command?: Command): void => {
    if (!command) return
    close()
    command.run()
  }
  return (
    <Dialog title="Go to" close={close} className="palette">
      <input
        autoFocus
        role="combobox"
        aria-expanded="true"
        aria-controls="commands"
        aria-activedescendant={found[index] ? `command-${index}` : undefined}
        aria-label="Go to a request or command"
        placeholder="Go to a request or command"
        value={search}
        onChange={(e) => (setSearch(e.target.value), setIndex(0))}
        onKeyDown={(event) => {
          const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
          if (step) {
            event.preventDefault()
            setIndex((index + step + found.length) % (found.length || 1))
          } else if (event.key === 'Enter') {
            event.preventDefault()
            choose(found[index])
          }
        }}
      />
      <ul id="commands" role="listbox">
        {found.map((command, i) => (
          <li
            key={`${command.title}${i}`}
            id={`command-${i}`}
            role="option"
            aria-selected={i === index}
            ref={(element) => void (i === index && element?.scrollIntoView({ block: 'nearest' }))}
            onClick={() => choose(command)}
          >
            <span className="text">{command.title}</span>
            <span className="quiet">{command.hint}</span>
          </li>
        ))}
        {!found.length && <li className="quiet">Nothing matches.</li>}
      </ul>
    </Dialog>
  )
}
