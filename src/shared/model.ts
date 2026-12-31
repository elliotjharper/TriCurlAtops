import { z } from 'zod'

export const pairSchema = z.object({ name: z.string(), value: z.string(), enabled: z.boolean().optional() })
export type Pair = z.infer<typeof pairSchema>

export const authSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('inherit') }),
  z.object({ type: z.literal('none') }),
  z.object({ type: z.literal('basic'), username: z.string().default(''), password: z.string().default('') }),
  z.object({ type: z.literal('bearer'), token: z.string().default('') }),
  z.object({
    type: z.literal('apikey'),
    name: z.string().default(''),
    value: z.string().default(''),
    in: z.enum(['header', 'query']).default('header')
  })
])
export type Auth = z.infer<typeof authSchema>

export const multipartFieldSchema = pairSchema.extend({ file: z.boolean().optional() })
export type MultipartField = z.infer<typeof multipartFieldSchema>

export const bodySchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('none') }),
  z.object({ type: z.literal('json'), text: z.string().default('') }),
  z.object({ type: z.literal('text'), text: z.string().default('') }),
  z.object({ type: z.literal('form'), fields: z.array(pairSchema).default([]) }),
  z.object({ type: z.literal('multipart'), fields: z.array(multipartFieldSchema).default([]) }),
  z.object({ type: z.literal('file'), path: z.string().default('') })
])
export type Body = z.infer<typeof bodySchema>

// Loose, because keys that Tern does not know must survive a save.
export const requestSchema = z.looseObject({
  name: z.string().default(''),
  method: z
    .string()
    .regex(/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/, 'is not a valid HTTP method')
    .default('GET'),
  url: z.string().default(''),
  disabledParams: z.array(pairSchema).default([]),
  headers: z.array(pairSchema).default([]),
  auth: authSchema.default({ type: 'inherit' }),
  body: bodySchema.default({ type: 'none' })
})
export type RequestDefinition = z.infer<typeof requestSchema>

export const folderSchema = z.looseObject({
  headers: z.array(pairSchema).default([]),
  auth: authSchema.default({ type: 'inherit' })
})
export type FolderSettings = z.infer<typeof folderSchema>

const variablesSchema = z.record(z.string(), z.coerce.string())
export type Variables = Record<string, string>

export const environmentSchema = z.looseObject({
  name: z.string().default(''),
  protected: z.boolean().default(false),
  variables: variablesSchema.default({})
})

export const environmentsSchema = z.object({
  shared: variablesSchema,
  environments: z.array(environmentSchema.extend({ id: z.string() }))
})
export type Environments = z.infer<typeof environmentsSchema>
export type Environment = Environments['environments'][number]

export const workspaceSchema = z.looseObject({
  version: z.number().default(1),
  variables: variablesSchema.default({})
})

export const settingsSchema = z.object({
  /** The open workspace folder. Null means the built-in collection. */
  workspace: z.string().nullable().default(null),
  recentWorkspaces: z.array(z.string()).default([]),
  /** The active environment id for each collection, keyed by folder path. */
  activeEnvironment: z.record(z.string(), z.string()).default({}),
  lastRequest: z.record(z.string(), z.string()).default({}),
  /** Seconds to wait for response headers. Zero means no limit. */
  timeoutSeconds: z.number().min(0).max(3600).default(60),
  followRedirects: z.boolean().default(true),
  proxy: z.string().default(''),
  noProxy: z.string().default('localhost,127.0.0.1'),
  caFile: z.string().default(''),
  insecureHosts: z.array(z.string()).default([]),
  historyDays: z.number().int().min(1).max(3650).default(30),
  theme: z.enum(['system', 'light', 'dark']).default('system')
})
export type Settings = z.infer<typeof settingsSchema>

export const importPlanSchema = z.object({
  title: z.string(),
  requests: z.array(z.object({ folder: z.string(), definition: requestSchema })).max(5000),
  variables: variablesSchema,
  warnings: z.array(z.string())
})
export type ImportPlan = z.infer<typeof importPlanSchema>
