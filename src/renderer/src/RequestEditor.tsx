import { useState, type RefObject } from 'react'
import { METHODS } from '../../shared/constants'
import { looksLikeCurl } from '../../shared/curl'
import { formatJson } from '../../shared/json'
import type { Body, Environment, Environments, RequestDefinition } from '../../shared/model'
import { readQuery, writeQuery } from '../../shared/query'
import { toHttpUrl } from '../../shared/url'
import { resolve } from '../../shared/variables'
import { CodeEditor } from './CodeEditor'
import { AuthEditor, PairTable, Tabs } from './ui'

const TABS = ['Params', 'Headers', 'Auth', 'Body'] as const
const BODY_NAMES: Record<Body['type'], string> = { none: 'None', json: 'JSON', text: 'Text', form: 'Form', multipart: 'Multipart form', file: 'File' }

function switchBody(body: Body, type: Body['type']): Body {
  const text = 'text' in body ? body.text : ''
  const fields = 'fields' in body ? body.fields : []
  switch (type) {
    case 'json':
    case 'text':
      return { type, text }
    case 'form':
      return { type, fields: fields.filter((field) => !('file' in field && field.file)).map(({ name, value, enabled }) => ({ name, value, enabled })) }
    case 'multipart':
      return { type, fields }
    case 'file':
      return { type, path: '' }
    default:
      return { type: 'none' }
  }
}

function Preview({ url, environments, environment, open }: { url: string; environments: Environments; environment?: Environment; open: () => void }) {
  if (!url.trim()) return <div className="preview quiet">Type a URL, or paste a cURL command.</div>
  const missing = new Set<string>()
  const filled = resolve(url, { ...environments.shared, ...environment?.variables }, missing)
  if (missing.size) {
    return (
      <div className="preview problem">
        <span>{[...missing].join(', ')} {missing.size === 1 ? 'has' : 'have'} no value{environment ? ` in ${environment.name}` : ''}.</span>
        <button type="button" onClick={open}>Set variables</button>
      </div>
    )
  }
  try {
    return <div className="preview">Sends to <code>{toHttpUrl(filled).href}</code></div>
  } catch (error) {
    return <div className="preview problem">{(error as Error).message}</div>
  }
}

interface Props {
  definition: RequestDefinition
  onChange: (definition: RequestDefinition) => void
  environments: Environments
  environment?: Environment
  sending: boolean
  urlRef: RefObject<HTMLInputElement | null>
  send: () => void
  cancel: () => void
  pasteCurl: (text: string) => void
  openEnvironments: () => void
}

export function RequestEditor({ definition, onChange, environments, environment, sending, urlRef, send, cancel, pasteCurl, openEnvironments }: Props) {
  const { method, url, headers, auth, body, disabledParams } = definition
  const [tab, setTab] = useState<(typeof TABS)[number]>(() => (body.type !== 'none' ? 'Body' : 'Params'))
  const set = (patch: Partial<RequestDefinition>): void => onChange({ ...definition, ...patch })
  const methods: string[] = [...METHODS]
  if (!methods.includes(method)) methods.push(method)

  const query = readQuery(url)
  const params = [...query, ...disabledParams.map((pair) => ({ ...pair, enabled: false }))]
  const count = (n: number): number | null => n || null

  return (
    <section className="request" aria-label="Request">
      <div className="line">
        <select aria-label="Method" className={`method ${method}`} value={method} onChange={(e) => set({ method: e.target.value })}>
          {methods.map((name) => <option key={name}>{name}</option>)}
        </select>
        <input
          ref={urlRef}
          aria-label="URL"
          className="url"
          spellCheck={false}
          placeholder="https://api.example.com"
          value={url}
          onChange={(e) => set({ url: e.target.value })}
          onPaste={(event) => {
            const text = event.clipboardData.getData('text')
            if (!looksLikeCurl(text)) return
            event.preventDefault()
            pasteCurl(text)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.ctrlKey && !event.metaKey) send()
          }}
        />
        {sending ? (
          <button type="button" onClick={cancel}>Cancel</button>
        ) : (
          <button type="button" className="primary" disabled={!url.trim()} title="Ctrl+Enter" onClick={send}>Send</button>
        )}
      </div>
      <Preview url={url} environments={environments} environment={environment} open={openEnvironments} />
      <Tabs
        names={TABS}
        active={tab}
        pick={setTab}
        extra={{
          Params: count(query.length),
          Headers: count(headers.filter((h) => h.enabled !== false && h.name).length),
          Auth: auth.type !== 'inherit' && auth.type !== 'none' ? '•' : null,
          Body: body.type !== 'none' ? '•' : null
        }}
      />
      <div className="panel">
        {tab === 'Params' && (
          <PairTable
            kind="Parameter"
            rows={params}
            onChange={(rows) => {
              // An edited row loses its original spelling, so it is encoded again.
              const on = rows.filter((row) => row.enabled !== false).map((row) => {
                const { name, value, raw } = row as (typeof query)[number]
                const same = query.some((old) => old.raw === raw && old.name === name && old.value === value)
                return { name, value, raw: same ? raw : undefined }
              })
              set({
                url: writeQuery(url, on),
                disabledParams: rows.filter((row) => row.enabled === false).map(({ name, value }) => ({ name, value }))
              })
            }}
          />
        )}
        {tab === 'Headers' && <PairTable kind="Header" rows={headers} onChange={(next) => set({ headers: next })} />}
        {tab === 'Auth' && <AuthEditor auth={auth} onChange={(next) => set({ auth: next })} />}
        {tab === 'Body' && (
          <>
            <div className="row">
              <select aria-label="Body type" value={body.type} onChange={(e) => set({ body: switchBody(body, e.target.value as Body['type']) })}>
                {Object.entries(BODY_NAMES).map(([type, name]) => <option key={type} value={type}>{name}</option>)}
              </select>
              {body.type === 'json' && (
                <button type="button" disabled={formatJson(body.text) === null} onClick={() => set({ body: { ...body, text: formatJson(body.text) ?? body.text } })}>
                  Format
                </button>
              )}
              {body.type === 'json' && body.text.trim() && formatJson(body.text) === null && <span className="quiet">Not valid JSON yet</span>}
            </div>
            {(body.type === 'json' || body.type === 'text') && (
              <div className="editor">
                <CodeEditor label="Body" isJson={body.type === 'json'} value={body.text} onChange={(text) => set({ body: { ...body, text } })} />
              </div>
            )}
            {body.type === 'form' && <PairTable kind="Field" rows={body.fields} onChange={(fields) => set({ body: { type: 'form', fields } })} />}
            {body.type === 'multipart' && <PairTable kind="Field" files rows={body.fields} onChange={(fields) => set({ body: { type: 'multipart', fields } })} />}
            {body.type === 'file' && (
              <div className="row">
                <input aria-label="File path" className="grow" spellCheck={false} value={body.path} placeholder="File path" onChange={(e) => set({ body: { type: 'file', path: e.target.value } })} />
                <button
                  type="button"
                  onClick={async () => {
                    const path = await window.tern.pickFile()
                    if (path) set({ body: { type: 'file', path } })
                  }}
                >
                  Choose…
                </button>
              </div>
            )}
          </>
        )}
      </div>
    </section>
  )
}
