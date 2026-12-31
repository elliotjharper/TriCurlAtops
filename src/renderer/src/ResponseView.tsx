import { useEffect, useMemo, useState } from 'react'
import type { SendResult, Stage } from '../../shared/api'
import { formatJson } from '../../shared/json'
import type { Settings } from '../../shared/model'
import { CodeEditor } from './CodeEditor'
import { Tabs } from './ui'

const TABS = ['Body', 'Headers', 'Timing', 'Sent'] as const

export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  return bytes < 1024 ** 2 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / 1024 ** 2).toFixed(1)} MB`
}
export const time = (ms: number): string => (ms < 10 ? `${ms.toFixed(1)} ms` : ms < 10_000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`)

const STAGES: [Stage, string][] = [
  ['prepare', 'Prepare'],
  ['dns', 'Host'],
  ['connect', 'Connect'],
  ['tls', 'Secure'],
  ['response', 'Response'],
  ['download', 'Download']
]

const TITLES: Record<Stage, string> = {
  variables: 'A variable has no value',
  prepare: 'This request is not ready to send',
  dns: 'The host name was not found',
  connect: 'The server did not accept a connection',
  tls: 'The server’s certificate is not trusted',
  response: 'The server did not answer',
  download: 'The response stopped before the end'
}

export interface ResponseActions {
  notify: (message: string) => void
  openEnvironments: () => void
  openSettings: () => void
  changeSettings: (patch: Partial<Settings>) => Promise<void>
  retry: () => void
  settings: Settings
}

export function Waiting({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now())
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 100)
    return () => clearInterval(timer)
  }, [])
  return (
    <div className="empty">
      <h2>Waiting for a response</h2>
      <p className="quiet">{(Math.max(0, now - since) / 1000).toFixed(1)} seconds. Press Esc to cancel.</p>
    </div>
  )
}

function Failure({ result, actions }: { result: Extract<SendResult, { ok: false }>; actions: ResponseActions }) {
  const failedAt = STAGES.findIndex(([stage]) => stage === (result.stage === 'variables' ? 'prepare' : result.stage))
  const secure = result.sent?.url.startsWith('https:') ?? true
  const certificate = result.stage === 'tls' && /CERT|SIGNED|VERIFY|ISSUER|ALTNAME/i.test(result.code)
  const title = result.stage === 'tls' && !certificate ? 'A secure connection could not be made' : TITLES[result.stage]
  const { settings } = actions
  return (
    <div className="failure">
      <h2>{title}</h2>
      <p>{result.message}</p>
      <ol className="stages">
        {STAGES.filter(([stage]) => secure || stage !== 'tls').map(([stage, name]) => {
          const at = STAGES.findIndex(([other]) => other === stage)
          const state = at < failedAt ? 'done' : at === failedAt ? 'failed' : 'later'
          return (
            <li key={stage} className={state}>
              <b>{name}</b>
              <span>{state === 'done' ? 'Done' : state === 'failed' ? 'Failed here' : 'Not reached'}</span>
            </li>
          )
        })}
      </ol>
      <div className="row">
        {result.stage === 'variables' && <button type="button" className="primary" onClick={actions.openEnvironments}>Set variables</button>}
        {certificate && (
          <>
            <button
              type="button"
              className="primary"
              onClick={async () => {
                const caFile = await window.tern.pickFile()
                if (!caFile) return
                await actions.changeSettings({ caFile })
                actions.retry()
              }}
            >
              Choose a CA certificate
            </button>
            <button
              type="button"
              onClick={async () => {
                await actions.changeSettings({ insecureHosts: [...new Set([...settings.insecureHosts, result.host])] })
                actions.retry()
              }}
            >
              Skip checks for {result.host}
            </button>
          </>
        )}
        {(result.code === 'TIMEOUT' || result.stage === 'connect' || result.stage === 'dns') && (
          <button type="button" onClick={actions.openSettings}>Timeout and proxy settings</button>
        )}
        <button
          type="button"
          onClick={async () => {
            await window.tern.copyText(`${title}\n${result.message}\n${result.code}\n${result.sent ? `${result.sent.method} ${result.sent.url}` : ''}`)
            actions.notify('Details copied')
          }}
        >
          Copy details
        </button>
      </div>
      <p className="quiet">{result.code}</p>
    </div>
  )
}

const HeaderTable = ({ headers }: { headers: [string, string][] }) => (
  <table className="headers">
    <tbody>
      {headers.map(([name, value], index) => (
        <tr key={index}>
          <th scope="row">{name}</th>
          <td>{value}</td>
        </tr>
      ))}
    </tbody>
  </table>
)

export function ResponseView({ result, actions }: { result: SendResult; actions: ResponseActions }) {
  const [tab, setTab] = useState<(typeof TABS)[number]>('Body')
  const [raw, setRaw] = useState(false)
  const text = result.ok && result.body.kind === 'text' ? result.body.text : null
  const formatted = useMemo(() => (text === null ? null : formatJson(text)), [text])
  if (!result.ok) return <Failure result={result} actions={actions} />

  const { timing, sent, body, redirects } = result
  const phases: [string, number][] = [
    ['Host', timing.dns],
    ['Connect', timing.connect],
    ['Secure', timing.tls],
    ['Wait', timing.wait],
    ['Download', timing.download]
  ]
  const lastHop = phases.reduce((sum, [, ms]) => sum + ms, 0) || 1
  let offset = 0
  const save = async (): Promise<void> => {
    const file = await window.tern.saveBody(result.historyId)
    if (file) actions.notify(`Saved to ${file}`)
  }
  const host = new URL(sent.url).host

  return (
    <>
      <div className="summary">
        <h2 className={result.status >= 400 ? 'problem' : ''}>{result.status} {result.statusText}</h2>
        <span>{time(timing.total)}</span>
        <span>{size(result.bodyBytes)}</span>
        {redirects.length > 0 && <span>{redirects.length} {redirects.length === 1 ? 'redirect' : 'redirects'}</span>}
        {sent.url.startsWith('https:') && actions.settings.insecureHosts.includes(host) && <span className="badge">Certificate not checked</span>}
      </div>
      <Tabs names={TABS} active={tab} pick={setTab} extra={{ Headers: result.headers.length }} />
      {tab === 'Body' && (
        <div className="panel">
          <div className="row">
            {formatted !== null && (
              <label className="check"><input type="checkbox" checked={!raw} onChange={(e) => setRaw(!e.target.checked)} /> Format JSON</label>
            )}
            {text !== null && (
              <button
                type="button"
                onClick={async () => {
                  await window.tern.copyText(raw ? text : (formatted ?? text))
                  actions.notify('Response copied')
                }}
              >
                Copy
              </button>
            )}
            {body.kind !== 'empty' && <button type="button" onClick={save}>Save to file</button>}
            {body.kind === 'text' && body.truncated && <span className="quiet">Showing the first 5 MB. Saving keeps all of it.</span>}
          </div>
          {body.kind === 'empty' && <p className="quiet">The response has no body.</p>}
          {body.kind === 'binary' && <p className="quiet">This is binary data, so there is nothing to read here. Save it to open it in another app.</p>}
          {body.kind === 'image' && <div className="image"><img src={body.dataUrl} alt="Response body" /></div>}
          {text !== null && <div className="editor"><CodeEditor label="Response body" isJson={formatted !== null} value={raw ? text : (formatted ?? text)} /></div>}
        </div>
      )}
      {tab === 'Headers' && <div className="panel"><HeaderTable headers={result.headers} /></div>}
      {tab === 'Timing' && (
        <div className="panel">
          {phases.map(([name, ms]) => {
            const left = (offset / lastHop) * 100
            offset += ms
            return (
              <div className="phase" key={name}>
                <span>{name}</span>
                <div><i style={{ marginLeft: `${left}%`, width: `${Math.max((ms / lastHop) * 100, 0.4)}%` }} /></div>
                <span>{time(ms)}</span>
              </div>
            )
          })}
          {redirects.length > 0 && (
            <>
              <p>These phases are for the last address. The total of {time(timing.total)} includes the redirects:</p>
              <ol>{redirects.map((r, i) => <li key={i}>{r.status} from <code>{r.url}</code></li>)}</ol>
            </>
          )}
        </div>
      )}
      {tab === 'Sent' && (
        <div className="panel">
          <p><b>{sent.method}</b> <code>{sent.url}</code></p>
          <HeaderTable headers={sent.headers} />
          {sent.body && <pre>{sent.body}</pre>}
        </div>
      )}
    </>
  )
}
