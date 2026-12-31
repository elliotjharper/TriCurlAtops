import { describe, expect, it } from 'vitest'
import { parseCurl, toCurl } from './curl'
import { formatJson } from './json'
import { readQuery, writeQuery } from './query'
import { resolve } from './variables'

describe('resolve', () => {
  const run = (text: string, variables: Record<string, string>) => {
    const missing = new Set<string>()
    return [resolve(text, variables, missing), [...missing]]
  }
  it('fills nested variables', () => {
    expect(run('{{base}}/{{ v }}', { base: 'https://{{host}}', host: 'a.test', v: '1' })).toEqual(['https://a.test/1', []])
  })
  it('reports unknown names, loops and built-in object names', () => {
    expect(run('{{a}} {{x}} {{toString}}', { a: '{{b}}', b: '{{a}}' })[1]).toEqual(['a', 'x', 'toString'])
  })
  it('does not treat replacement patterns in a value as special', () => {
    expect(run('{{a}}', { a: "$& $1 $'" })[0]).toBe("$& $1 $'")
  })
  it('generates values', () => expect(run('{{$uuid}}', {})[0]).toMatch(/^[\da-f-]{36}$/))
})

describe('query rows', () => {
  it('leaves untouched parameters exactly as written', () => {
    const url = 'https://a.test/x?q=a+b&flag&bad=%zz&t={{token}}#top'
    expect(readQuery(url).map(({ name, value }) => [name, value])).toEqual([['q', 'a b'], ['flag', ''], ['bad', '%zz'], ['t', '{{token}}']])
    expect(writeQuery(url, readQuery(url))).toBe(url)
  })
  it('encodes an edited row and keeps variables readable', () => {
    expect(writeQuery('/x', [{ name: 'q', value: 'a&b {{c d}}' }])).toBe('/x?q=a%26b%20{{c d}}')
  })
  it('drops the question mark with the last row', () => expect(writeQuery('/x?a=1#h', [])).toBe('/x#h'))
})

describe('formatJson', () => {
  it('keeps large numbers, repeated keys and escapes', () => {
    expect(formatJson('{"id":12345678901234567890,"id":1.0,"s":"a\\"{,","e":{},"l":[],"n":[1,[2]]}')).toBe(
      '{\n  "id": 12345678901234567890,\n  "id": 1.0,\n  "s": "a\\"{,",\n  "e": {},\n  "l": [],\n  "n": [\n    1,\n    [\n      2\n    ]\n  ]\n}'
    )
  })
  it('returns null for other text', () => expect(formatJson('<p>')).toBeNull())
})

describe('parseCurl', () => {
  it('reads a command copied from a browser', () => {
    const { definition, warnings } = parseCurl(`curl 'https://a.test/v1' \\
      -H 'accept: application/json' -H 'content-type: application/json' \\
      -H 'authorization: Bearer abc' --data-raw $'{"n":"it\\'s \\u0021"}' --compressed --limit-rate 100k`)
    expect(definition).toMatchObject({
      method: 'POST', url: 'https://a.test/v1', auth: { type: 'bearer', token: 'abc' }, body: { type: 'json', text: '{"n":"it\'s !"}' }
    })
    expect(definition.headers.map((h) => h.name)).toEqual(['accept', 'content-type'])
    expect(warnings).toEqual(['--limit-rate 100k'])
  })
  it('reads joined short options, basic auth and forms', () => {
    expect(parseCurl('curl -sSXPUT -u me:p:w -d a=1 -d b=x%20y a.test').definition).toMatchObject({
      method: 'PUT', url: 'a.test', auth: { type: 'basic', username: 'me', password: 'p:w' },
      body: { type: 'form', fields: [{ name: 'a', value: '1' }, { name: 'b', value: 'x y' }] }
    })
    expect(parseCurl('curl a.test -F doc=@/tmp/a.pdf -F n=1').definition.body).toEqual({
      type: 'multipart', fields: [{ name: 'doc', value: '/tmp/a.pdf', file: true }, { name: 'n', value: '1' }]
    })
  })
  it('moves data into the URL with -G', () => {
    expect(parseCurl('curl -G a.test?x=1 -d y=2').definition).toMatchObject({ method: 'GET', url: 'a.test?x=1&y=2', body: { type: 'none' } })
  })
  it('refuses a command without a URL', () => expect(() => parseCurl('curl -v')).toThrow('no URL'))
  it('reads back what toCurl writes', () => {
    const command = toCurl({ method: 'PATCH', url: 'https://a.test/?q=1', headers: [['X-A', "it's"]], body: { type: 'text', text: '@not a file' } })
    expect(parseCurl(command)).toMatchObject({
      definition: { method: 'PATCH', headers: [{ name: 'X-A', value: "it's" }, {}], body: { type: 'text', text: '@not a file' } }, warnings: []
    })
  })
})
