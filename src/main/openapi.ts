import { parse } from 'yaml'
import type { Auth, Body, ImportPlan, Pair } from '../shared/model'
import { encodeQueryPart } from '../shared/query'

type Json = Record<string, any>
const METHODS = ['get', 'post', 'put', 'patch', 'delete', 'head', 'options']

/** Turns an OpenAPI 3 document into requests, listing everything that could not be converted. */
export function planOpenApi(text: string): ImportPlan {
  const document = parse(text, { maxAliasCount: 1000 }) as Json | null
  if (!document || typeof document !== 'object') throw new Error('This file is not an OpenAPI document.')
  if (document['swagger']) throw new Error('This is a Swagger 2 file. Tern reads OpenAPI 3.')
  if (!/^3\./.test(String(document['openapi'] ?? ''))) throw new Error('This file is not an OpenAPI 3 document.')

  const warnings = new Set<string>()
  const variables: Record<string, string> = {}
  const deref = (node: any, depth = 0): any => {
    if (!node || typeof node !== 'object' || typeof node.$ref !== 'string') return node
    if (!node.$ref.startsWith('#/') || depth > 20) {
      warnings.add(`The reference ${node.$ref} was not followed.`)
      return undefined
    }
    const target = node.$ref
      .slice(2)
      .split('/')
      .reduce((at: any, key: string) => at?.[decodeURIComponent(key).replaceAll('~1', '/').replaceAll('~0', '~')], document)
    return deref(target, depth + 1)
  }

  const sample = (source: any, open: any[] = []): unknown => {
    const schema = deref(source)
    if (!schema || typeof schema !== 'object' || open.includes(schema) || open.length > 8) return null
    const inside = [...open, schema]
    if (schema.example !== undefined) return schema.example
    if (schema.examples?.[0] !== undefined) return schema.examples[0]
    if (schema.default !== undefined) return schema.default
    if (schema.const !== undefined) return schema.const
    if (schema.enum) return schema.enum[0]
    if (schema.allOf) {
      const parts = schema.allOf.map((part: unknown) => sample(part, inside))
      return parts.every((part: unknown) => part && typeof part === 'object') ? Object.assign({}, ...parts) : parts[0]
    }
    const option = schema.oneOf?.[0] ?? schema.anyOf?.[0]
    if (option) return sample(option, inside)
    const type = Array.isArray(schema.type) ? schema.type.find((t: string) => t !== 'null') : schema.type
    if (type === 'object' || schema.properties) {
      return Object.fromEntries(Object.entries(schema.properties ?? {}).map(([key, value]) => [key, sample(value, inside)]))
    }
    if (type === 'array') return [sample(schema.items, inside)]
    if (type === 'integer' || type === 'number') return schema.minimum ?? 0
    if (type === 'boolean') return true
    if (schema.format === 'date-time') return '2026-01-01T00:00:00Z'
    if (schema.format === 'date') return '2026-01-01'
    if (schema.format === 'uuid') return '00000000-0000-0000-0000-000000000000'
    return type === 'string' ? '' : null
  }
  const plain = (value: unknown): string =>
    value === null || value === undefined ? '' : typeof value === 'object' ? JSON.stringify(value) : String(value)
  const exampleOf = (holder: any): unknown =>
    holder?.example ?? deref(Object.values(holder?.examples ?? {})[0])?.value ?? sample(holder?.schema)

  const server = document['servers']?.[0]
  variables['baseUrl'] = String(server?.url ?? 'http://localhost')
    .replace(/\{(.+?)\}/g, (_, name: string) => server?.variables?.[name]?.default ?? name)
    .replace(/\/$/, '')
  if (variables['baseUrl'].startsWith('/') || !variables['baseUrl']) {
    warnings.add('The document gives no host, so baseUrl starts with http://localhost.')
    variables['baseUrl'] = `http://localhost${variables['baseUrl']}`
  }

  const authFor = (security: any): Auth => {
    const name = Object.keys(security?.[0] ?? {})[0]
    if (!name) return { type: 'none' }
    const scheme = deref(document['components']?.securitySchemes?.[name])
    const kind = String(scheme?.scheme ?? '').toLowerCase()
    if (scheme?.type === 'http' && kind === 'basic') return { type: 'basic', username: '{{username}}', password: '{{password}}' }
    if ((scheme?.type === 'http' && kind === 'bearer') || scheme?.type === 'oauth2' || scheme?.type === 'openIdConnect') {
      if (scheme.type !== 'http') warnings.add(`${name}: Tern cannot fetch an OAuth token. Paste one into the variable called token.`)
      return { type: 'bearer', token: '{{token}}' }
    }
    if (scheme?.type === 'apiKey' && scheme.in !== 'cookie') return { type: 'apikey', name: scheme.name, value: '{{apiKey}}', in: scheme.in }
    warnings.add(`${name}: this kind of sign-in was not converted.`)
    return { type: 'none' }
  }

  const requests: ImportPlan['requests'] = []
  for (const [route, rawItem] of Object.entries((document['paths'] ?? {}) as Json)) {
    const item = deref(rawItem) as Json | undefined
    for (const method of METHODS) {
      const operation = item?.[method] as Json | undefined
      if (!operation) continue
      const parameters = new Map<string, Json>()
      for (const raw of [...(item!['parameters'] ?? []), ...(operation['parameters'] ?? [])]) {
        const parameter = deref(raw)
        if (parameter) parameters.set(`${parameter.in}:${parameter.name}`, parameter)
      }
      const query: string[] = []
      const disabledParams: Pair[] = []
      const headers: Pair[] = []
      for (const parameter of parameters.values()) {
        const value = plain(exampleOf(parameter))
        if (parameter['in'] === 'path') {
          const key = String(parameter['name']).replace(/[^\w.-]/g, '_')
          if (value) variables[key] ??= value
        } else if (parameter['in'] === 'query') {
          if (parameter['required']) query.push(`${encodeQueryPart(parameter['name'])}=${encodeQueryPart(value)}`)
          else disabledParams.push({ name: parameter['name'], value })
        } else if (parameter['in'] === 'header') {
          headers.push({ name: parameter['name'], value, ...(!parameter['required'] && { enabled: false }) })
        } else warnings.add(`${method.toUpperCase()} ${route}: the cookie ${parameter['name']} was not converted.`)
      }

      const content = (deref(operation['requestBody'])?.content ?? {}) as Json
      const types = Object.keys(content)
      const type = types.find((t) => /json/i.test(t)) ?? types[0]
      let body: Body = { type: 'none' }
      if (type) {
        const example = exampleOf(content[type])
        const fields = Object.entries(example && typeof example === 'object' ? example : {}).map(([name, value]) => ({ name, value: plain(value) }))
        if (/json/i.test(type)) body = { type: 'json', text: JSON.stringify(example, null, 2) }
        else if (/x-www-form-urlencoded/i.test(type)) body = { type: 'form', fields }
        else if (/multipart/i.test(type)) body = { type: 'multipart', fields }
        else body = { type: 'text', text: plain(example) }
        if (!/^(application\/json|application\/x-www-form-urlencoded|multipart\/form-data|text\/plain)$/i.test(type)) {
          headers.push({ name: 'Content-Type', value: type })
        }
      }

      const path = route.replace(/\{(.+?)\}/g, (_, name: string) => `{{${name.replace(/[^\w.-]/g, '_')}}}`)
      requests.push({
        folder: String(operation['tags']?.[0] ?? ''),
        definition: {
          name: String(operation['summary'] || operation['operationId'] || ''),
          method: method.toUpperCase(),
          url: `{{baseUrl}}${path}${query.length ? `?${query.join('&')}` : ''}`,
          disabledParams,
          headers,
          auth: authFor(operation['security'] ?? document['security']),
          body
        }
      })
    }
  }
  if (!requests.length) throw new Error('This document describes no requests.')
  return { title: String(document['info']?.title ?? 'OpenAPI document'), requests, variables, warnings: [...warnings] }
}
