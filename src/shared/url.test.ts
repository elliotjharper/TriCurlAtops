import { describe, expect, it } from 'vitest'
import { toHttpUrl } from './url'

describe('toHttpUrl', () => {
  it.each([
    ['https://api.example.com/v1', 'https://api.example.com/v1'],
    ['api.example.com/v1', 'https://api.example.com/v1'],
    ['localhost:3000/health', 'http://localhost:3000/health'],
    ['127.0.0.1:8080', 'http://127.0.0.1:8080/'],
    ['localhost.example.com', 'https://localhost.example.com/']
  ])('reads %s as %s', (typed, expected) => {
    expect(toHttpUrl(typed).href).toBe(expected)
  })

  it.each(['file:///etc/passwd', 'ftp://example.com', 'https://', 'not a url'])('refuses %s', (typed) => {
    expect(() => toHttpUrl(typed)).toThrow()
  })
})
