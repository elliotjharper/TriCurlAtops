import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import https from 'node:https'
import type { AddressInfo } from 'node:net'
import path from 'node:path'
import { expect, type Page } from '@playwright/test'
import { test } from './fixtures'

const newRequest = async (page: Page, url: string) => {
  await page.keyboard.press('Control+n')
  await expect(page.getByLabel('URL', { exact: true })).toBeFocused()
  await page.keyboard.type(url)
}
const response = (page: Page) => page.getByRole('region', { name: 'Response' })
const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/shots/${name}.png` })

test('sends a first request with no setup, and remembers it', async ({ tern }) => {
  const first = await tern.start()
  let { page } = first
  await expect(page.getByRole('heading', { name: 'Send a request' })).toBeVisible()
  await shot(page, 'home')
  await newRequest(page, `${tern.server}/v1/items?a=1`)
  await expect(page.getByText(`http://${tern.server}/v1/items?a=1`)).toBeVisible()
  await page.getByLabel('Parameter 2 name').fill('q')
  await page.getByLabel('Parameter 2 value').fill('x & y')
  await expect(page.getByLabel('URL', { exact: true })).toHaveValue(`${tern.server}/v1/items?a=1&q=x%20%26%20y`)
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByRole('heading', { name: '200 OK' })).toBeVisible()
  await expect(response(page).getByText('/v1/items?a=1&q=x%20%26%20y')).toBeVisible()
  await shot(page, 'request')
  for (const tab of ['Headers', 'Timing', 'Sent']) {
    await response(page).getByRole('tab', { name: tab }).click()
    await shot(page, `response-${tab.toLowerCase()}`)
  }

  // The page must stay cut off from Node and from the network.
  expect(await page.locator('.response img').count()).toBe(0)
  expect(await page.evaluate(() => 'require' in globalThis || 'process' in globalThis)).toBe(false)
  expect(await page.evaluate(() => fetch('https://example.com').then(() => 'sent', () => 'blocked'))).toBe('blocked')

  // Closing straight after typing must not lose the last edit.
  await page.getByLabel('Request name').fill('List items')
  await first.app.close()
  page = (await tern.start()).page
  await expect(page.getByLabel('Request name')).toHaveValue('List items')
  expect(fs.readFileSync(path.join(tern.data, 'collection/requests/request.yaml'), 'utf8')).toContain('name: List items')
})

test('fills variables, stops on a missing one, and guards a protected environment', async ({ tern }) => {
  const { page } = await tern.start()
  await newRequest(page, '{{base}}/v1/{{who}}')
  await expect(page.getByText('base, who have no value.')).toBeVisible()
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByRole('heading', { name: 'A variable has no value' })).toBeVisible()
  await shot(page, 'missing')
  await response(page).getByRole('button', { name: 'Set variables' }).click()
  for (const [name, value] of [['base', tern.server], ['who', 'shared']] as const) {
    await page.getByLabel('New variable name').fill(name)
    await page.keyboard.press('Enter')
    await page.getByLabel(`${name}, shared`).fill(value)
  }
  await page.getByLabel('New environment name').fill('Production')
  await page.keyboard.press('Enter')
  await page.getByLabel('who, Production').fill('live')
  await page.getByLabel('Protected').check()
  await shot(page, 'environments')
  await page.getByRole('button', { name: '/v1/{{who}}', exact: false }).first().click()
  await page.getByLabel('Method').selectOption('POST')
  await page.getByRole('button', { name: 'Send', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Send to Production?' })).toBeVisible()
  await page.getByRole('button', { name: 'Send POST' }).click()
  await expect(response(page).getByText('"/v1/live"')).toBeVisible()
  await page.getByLabel('Environment', { exact: true }).selectOption('No environment')
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByText('"/v1/shared"')).toBeVisible()
})

test('uses a workspace folder only when asked, and notices edits made elsewhere', async ({ tern }) => {
  const { app, page } = await tern.start()
  const folder = path.join(tern.dir, 'my-api')
  fs.mkdirSync(folder)
  await tern.answerDialogs(app, folder)
  await page.getByRole('button', { name: 'My requests' }).click()
  await page.getByRole('menuitem', { name: 'Open or create a workspace…' }).click()
  await expect(page.getByRole('button', { name: 'my-api' })).toBeVisible()
  await newRequest(page, 'one.test')
  const file = path.join(folder, 'requests/request.yaml')
  await expect.poll(() => fs.readFileSync(file, 'utf8')).toContain('url: one.test')

  fs.writeFileSync(file, 'url: disk.test\n')
  await page.evaluate(() => dispatchEvent(new Event('focus')))
  await expect(page.getByLabel('URL', { exact: true })).toHaveValue('disk.test')

  fs.writeFileSync(file, 'url: theirs.test\n')
  await page.getByLabel('URL', { exact: true }).fill('mine.test')
  await expect(page.getByRole('heading', { name: 'This request also changed on disk' })).toBeVisible()
  expect(fs.readFileSync(file, 'utf8')).toBe('url: theirs.test\n')
  await page.getByRole('button', { name: 'Keep mine' }).click()
  await expect.poll(() => fs.readFileSync(file, 'utf8')).toContain('mine.test')

  fs.writeFileSync(file, 'url: again.test\n')
  await page.getByLabel('URL', { exact: true }).fill('mine2.test')
  await page.getByRole('button', { name: 'Use the version on disk' }).click()
  await expect(page.getByLabel('URL', { exact: true })).toHaveValue('again.test')

  await page.getByRole('button', { name: 'my-api' }).click()
  await page.getByRole('menuitem', { name: 'My requests' }).click()
  await expect(page.getByRole('heading', { name: 'Send a request' })).toBeVisible()
})

test('takes cURL in and out, and organises requests', async ({ tern }) => {
  const { app, page } = await tern.start()
  await newRequest(page, '')
  await page.getByLabel('URL', { exact: true }).evaluate((input, text) => {
    const clipboardData = new DataTransfer()
    clipboardData.setData('text', text)
    input.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
  }, `curl -X PUT ${tern.server}/v1/a -H 'Authorization: Bearer tok' -H 'Content-Type: application/json' -d '{"n":12345678901234567890}'`)
  await expect(page.getByLabel('Method')).toHaveValue('PUT')
  await page.getByRole('region', { name: 'Request' }).getByRole('tab', { name: 'Body' }).click()
  await page.getByRole('button', { name: 'Format', exact: true }).click()
  await expect(page.getByLabel('Body', { exact: true }).getByText('12345678901234567890')).toBeVisible()
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByText('"Bearer tok"')).toBeVisible()
  await shot(page, 'body')

  await page.getByRole('button', { name: 'Collection options' }).click()
  await page.getByRole('menuitem', { name: 'New folder' }).click()
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Things')
  await page.keyboard.press('Enter')
  await page.getByRole('button', { name: 'More for /v1/a' }).click()
  await page.getByRole('menuitem', { name: 'Rename or move' }).click()
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Put a')
  await page.getByRole('combobox', { name: 'Folder' }).selectOption('Things')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByLabel('Request name')).toHaveValue('Put a')
  expect(fs.existsSync(path.join(tern.data, 'collection/requests/Things/put-a.yaml'))).toBe(true)
  await expect(response(page).getByRole('heading', { name: '200 OK' })).toBeVisible()

  await page.getByRole('button', { name: 'More for Put a' }).click()
  await page.getByRole('menuitem', { name: 'Copy as cURL' }).click()
  await expect(page.getByText('Copied as cURL')).toBeVisible()
  expect(await app.evaluate(({ clipboard }) => clipboard.readText())).toContain(`curl -X PUT http://${tern.server}/v1/a`)

  await page.getByRole('button', { name: 'More for folder Things' }).click()
  await page.getByRole('menuitem', { name: 'Delete' }).click()
  await page.getByRole('button', { name: 'Delete folder' }).click()
  await expect(page.getByRole('heading', { name: 'Send a request' })).toBeVisible()
})

test('imports OpenAPI, then goes to a request from the keyboard', async ({ tern }) => {
  const { app, page } = await tern.start()
  const file = path.join(tern.dir, 'api.yaml')
  fs.writeFileSync(file, `openapi: 3.0.0\ninfo: { title: Shop }\nservers: [{ url: 'http://${tern.server}' }]\npaths:\n  /items: { get: { summary: List items, tags: [Items] }, post: { summary: Add item, tags: [Items] } }\n`)
  await tern.answerDialogs(app, file)
  await page.getByRole('button', { name: 'Import' }).first().click()
  await page.getByRole('button', { name: 'Choose an OpenAPI 3 file' }).click()
  await expect(page.getByText('Creates 2 requests in a new folder.')).toBeVisible()
  await shot(page, 'import')
  await page.getByRole('dialog').getByRole('button', { name: 'Import', exact: true }).click()
  await expect(page.getByText('Imported 2 requests')).toBeVisible()
  await page.keyboard.press('Control+k')
  await page.keyboard.type('list items')
  await shot(page, 'palette')
  await page.keyboard.press('Enter')
  await expect(page.getByLabel('Request name')).toHaveValue('List items')
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByRole('heading', { name: '200 OK' })).toBeVisible()
})

test('explains a failure, cancels, and keeps history', async ({ tern }) => {
  const { app, page } = await tern.start()
  await newRequest(page, '127.0.0.1:1/x')
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByRole('heading', { name: 'The server did not accept a connection' })).toBeVisible()
  await shot(page, 'failure')
  const url = page.getByLabel('URL', { exact: true })
  await url.fill(`${tern.server}/hang`)
  await page.keyboard.press('Control+Enter')
  await expect(page.getByRole('heading', { name: 'Waiting for a response' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('heading', { name: 'Waiting for a response' })).toBeHidden()
  await url.fill(`${tern.server}/ok`)
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByRole('heading', { name: '200 OK' })).toBeVisible()

  await page.keyboard.press('Control+h')
  const list = page.getByRole('region', { name: 'History', exact: true })
  await expect(list.getByRole('listitem')).toHaveCount(2)
  await page.getByLabel('Search history').fill('200')
  await expect(list.getByRole('listitem')).toHaveCount(1)
  await list.getByRole('button', { name: '/ok' }).click()
  await shot(page, 'history')
  const saved = path.join(tern.dir, 'saved.json')
  await tern.answerDialogs(app, saved)
  await page.getByRole('button', { name: 'Save to file' }).click()
  await expect(page.getByText('Saved to')).toBeVisible()
  expect(JSON.parse(fs.readFileSync(saved, 'utf8')).url).toBe('/ok')
  await page.getByRole('button', { name: 'Resend' }).click()
  await expect(list.getByRole('listitem')).toHaveCount(2)

  await page.keyboard.press('Control+,')
  await page.getByLabel('Theme').selectOption('dark')
  await expect.poll(() => page.evaluate(() => matchMedia('(prefers-color-scheme: dark)').matches)).toBe(true)
  await shot(page, 'settings-dark')
  await page.keyboard.press('Control+h')
  await list.getByRole('listitem').getByRole('button').first().click()
  await shot(page, 'history-dark')
})

test('stays responsive with a large JSON response', async ({ tern }) => {
  const { page } = await tern.start()
  await newRequest(page, `${tern.server}/big`)
  await page.keyboard.press('Control+Enter')
  await expect(response(page).getByRole('heading', { name: '200 OK' })).toBeVisible()
  await expect(response(page).getByText('"item 0"')).toBeVisible()
  const slowest = await page.evaluate(async () => {
    const scroller = document.querySelector('.response .cm-scroller')!
    let worst = 0
    for (let i = 0; i < 30; i++) {
      const start = performance.now()
      scroller.scrollTop += 5000
      await new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve)))
      worst = Math.max(worst, performance.now() - start)
    }
    return worst
  })
  console.log(`Slowest scroll step: ${Math.round(slowest)} ms`)
  expect(slowest).toBeLessThan(250)
})

test('starts a request from a pasted command, and handles an untrusted certificate', async ({ tern }) => {
  const { page } = await tern.start()
  const [key, cert] = [path.join(tern.dir, 'key.pem'), path.join(tern.dir, 'cert.pem')]
  execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-keyout', key,
    '-out', cert, '-days', '2', '-subj', '/CN=localhost'], { stdio: 'ignore', env: { ...process.env, MSYS_NO_PATHCONV: '1' } })
  const server = https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert) }, (_req, res) => res.end('secure text'))
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  try {
    await page.evaluate((text) => {
      const clipboardData = new DataTransfer()
      clipboardData.setData('text', text)
      document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true }))
    }, `curl https://127.0.0.1:${(server.address() as AddressInfo).port}/s`)
    await expect(page.getByLabel('URL', { exact: true })).toHaveValue(/^https:.*\/s$/)
    await page.keyboard.press('Control+Enter')
    await expect(page.getByRole('heading', { name: 'The server’s certificate is not trusted' })).toBeVisible()
    await shot(page, 'certificate')
    await page.getByRole('button', { name: /^Skip checks for/ }).click()
    await expect(response(page).getByText('secure text')).toBeVisible()
    await expect(page.getByText('Certificate not checked')).toBeVisible()
  } finally {
    server.closeAllConnections()
    server.close()
  }
})
