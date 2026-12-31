import { expect, it } from 'vitest'
import { planOpenApi } from './openapi'

const document = `
openapi: 3.0.3
info: { title: Shop }
servers: [{ url: 'https://{region}.a.test/v1/', variables: { region: { default: eu } } }]
security: [{ key: [] }]
components:
  securitySchemes: { key: { type: http, scheme: bearer } }
  schemas:
    Node: { type: object, properties: { id: { type: integer }, child: { $ref: '#/components/schemas/Node' } } }
paths:
  /items/{itemId}:
    parameters: [{ name: itemId, in: path, required: true, schema: { type: string }, example: i1 }]
    get:
      tags: [Items]
      summary: Get item
      security: []
      parameters: [{ name: q, in: query, schema: { type: string } }, { name: v, in: query, required: true, example: a b }]
    put: { requestBody: { content: { application/json: { schema: { $ref: '#/components/schemas/Node' } } } } }
`

it('plans requests, variables and auth', () => {
  const plan = planOpenApi(document)
  expect(plan).toMatchObject({ title: 'Shop', variables: { baseUrl: 'https://eu.a.test/v1', itemId: 'i1' }, warnings: [] })
  expect(plan.requests[0]).toMatchObject({
    folder: 'Items',
    definition: { name: 'Get item', url: '{{baseUrl}}/items/{{itemId}}?v=a%20b', disabledParams: [{ name: 'q', value: '' }], auth: { type: 'none' } }
  })
  expect(plan.requests[1]!.definition).toMatchObject({ method: 'PUT', auth: { type: 'bearer', token: '{{token}}' } })
  expect(plan.requests[1]!.definition.body).toEqual({ type: 'json', text: '{\n  "id": 0,\n  "child": null\n}' })
})

it.each([['swagger: "2.0"', 'Swagger 2'], ['a: 1', 'not an OpenAPI 3'], ['openapi: 3.1.0\npaths: {}', 'no requests']])('refuses %s', (text, message) => {
  expect(() => planOpenApi(text)).toThrow(message)
})
