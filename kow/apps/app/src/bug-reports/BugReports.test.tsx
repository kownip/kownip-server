import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { app } from './testApp'
import { ADMIN, bugServer } from './testServer'

// Each test is a user of its own, so it has its own draft: the keepers live as long as the page.
let user = 0
let server: ReturnType<typeof bugServer>
const start = (who: object = {}) => { server = bugServer({ ...ADMIN, id: `u${++user}`, ...who }) }
beforeEach(() => { localStorage.clear(); start() })
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  // A reload gives a new page its own keepers; here the next one starts with nothing to save.
  localStorage.clear()
})

const button = () => screen.findByRole('button', { name: /^Report a bug/ })
/** Opens the form. */
async function form() {
  fireEvent.click(await button())
  const dialog = await screen.findByRole('dialog', { name: 'Report a bug' })
  const field = within(dialog).getByRole('textbox', { name: 'What went wrong?' })
  return { dialog, field, send: within(dialog).getByRole('button', { name: 'Send' }) }
}
const close = (dialog: HTMLElement) => fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }))
const type = (field: HTMLElement, value: string) => fireEvent.change(field, { target: { value } })
const png = (name = 'image.png') => new File(['pixels'], name, { type: 'image/png' })
const paste = (target: Element, files: File[], text = '') => fireEvent.paste(target, { clipboardData: { files, getData: () => text } })
const saved = (dialog: HTMLElement) => within(dialog).findByText('Saved')
const draft = () => server.drafts.get('new')
/** What a reload does to the page: the form and its keeper are gone, the browser's storage stays. */
async function reload() {
  cleanup()
  vi.resetModules()
}

test('the text is saved half a second after the last key, with the page it is about', async () => {
  app('/title/7')
  const { dialog, field } = await form()
  type(field, 'The sub')
  type(field, 'The subtitles stop')
  expect(within(dialog).getByText('Saving…')).toBeInTheDocument()
  expect(server.sent('PUT', '/drafts/new')).toHaveLength(0)
  await saved(dialog)
  expect(server.sent('PUT', '/drafts/new')).toHaveLength(1)
  expect(draft()).toMatchObject({ text: 'The subtitles stop', context: { page: '/title/7', version: '0.1' } })
  expect(within(dialog).getByText('/title/7')).toBeInTheDocument()
})

test('a pasted screenshot goes to the server at once, shows its progress and can be removed', async () => {
  server.hold = true
  app()
  const { dialog, field } = await form()
  expect(paste(field, [png()])).toBe(false) // the browser must not put anything in the field
  expect(await within(dialog).findByRole('progressbar')).toHaveAttribute('aria-valuenow', '50')
  await act(async () => { server.arrive.shift()!() })
  expect(within(dialog).queryByRole('progressbar')).toBeNull()
  expect(draft()?.images).toHaveLength(1)
  await saved(dialog)
  // A draft that is only a screenshot says where it was started too.
  expect(draft()?.context.page).toBe('/title/7')
  fireEvent.click(within(dialog).getByRole('button', { name: 'Remove image 1' }))
  expect(within(dialog).queryByRole('button', { name: 'Open image 1' })).toBeNull()
  await waitFor(() => expect(draft()).toBeUndefined())
})

test('an image can be pasted anywhere on the form, dropped, or picked; text in the clipboard stays text', async () => {
  app()
  const { dialog } = await form()
  paste(within(dialog).getByRole('button', { name: 'Send' }), [png()])
  fireEvent.drop(dialog.querySelector('.bug-note')!, { dataTransfer: { files: [png('dropped.png')] } })
  fireEvent.change(within(dialog).getByLabelText('Image files'), { target: { files: [png('picked.png')] } })
  await waitFor(() => expect(draft()?.images).toHaveLength(3))
  expect(paste(within(dialog).getByRole('textbox'), [png()], 'also text')).toBe(true)
  expect(paste(within(dialog).getByRole('textbox'), [], 'only text')).toBe(true)
})

test('a file that is not an image, or that the server refuses, is named and the rest stays', async () => {
  app()
  const { dialog, field } = await form()
  type(field, 'Keep me')
  fireEvent.change(within(dialog).getByLabelText('Image files'), { target: { files: [new File(['x'], 'notes.pdf', { type: 'application/pdf' })] } })
  expect(within(dialog).getByRole('alert')).toHaveTextContent('notes.pdf is not a PNG, JPEG, WebP or GIF image.')
  server.refuse = { status: 415, code: 'unsupported_media_type' }
  paste(field, [png()])
  await waitFor(() => expect(within(dialog).getByRole('alert')).toHaveTextContent('That file is not a PNG'))
  expect(within(dialog).queryByRole('button', { name: 'Open image 1' })).toBeNull()
  expect(field).toHaveValue('Keep me')
})

test('closing the form keeps the draft: a dot on the button, and all of it on opening again', async () => {
  app()
  const first = await form()
  type(first.field, 'Not finished')
  paste(first.field, [png()])
  close(first.dialog)
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(await screen.findByRole('button', { name: 'Report a bug. You have a draft.' })).toBeInTheDocument()
  const again = await form()
  expect(again.field).toHaveValue('Not finished')
  expect(await within(again.dialog).findByRole('button', { name: 'Open image 1' })).toBeInTheDocument()
})

test('leaving the page saves at once, with a request that outlives it', async () => {
  app()
  const { field } = await form()
  type(field, 'Half a sentence')
  fireEvent(window, new Event('pagehide'))
  await waitFor(() => expect(server.sent('PUT', '/drafts/new')).toHaveLength(1))
  expect(server.sent('PUT', '/drafts/new')[0]).toMatchObject({ keepalive: true, body: { text: 'Half a sentence' } })
})

test('after a reload the draft is back, with its text and its images', async () => {
  app()
  const { dialog, field } = await form()
  type(field, 'Before the reload')
  paste(field, [png()])
  await saved(dialog)
  await waitFor(() => expect(draft()?.images).toHaveLength(1))
  await reload()
  const { DraftKeeper } = await import('./draft')
  const keeper = new DraftKeeper(`u${user}`, 'new')
  keeper.open()
  await waitFor(() => expect(keeper.read()).toMatchObject({ ready: true, text: 'Before the reload', save: 'saved' }))
  expect(keeper.read().shots[0]?.url).toMatch(/\/drafts\/new\/images\/image\d+\.png$/)
})

test('what was typed without a connection is still there after a reload, and is saved when the server is back', async () => {
  app()
  const { dialog, field } = await form()
  server.down = true
  type(field, 'Typed offline')
  expect(await within(dialog).findByText('Not saved, trying again')).toBeInTheDocument()
  await reload()
  const { DraftKeeper } = await import('./draft')
  const keeper = new DraftKeeper(`u${user}`, 'new')
  keeper.open()
  await waitFor(() => expect(keeper.read()).toMatchObject({ ready: true, text: 'Typed offline', save: 'retrying' }))
  server.down = false
  keeper.retryNow()
  await waitFor(() => expect(draft()?.text).toBe('Typed offline'))
  await waitFor(() => expect(keeper.read().save).toBe('saved'))
})

test('the newer text wins: the server’s when another device wrote it later, this browser’s when its last save did not arrive', async () => {
  const { DraftKeeper } = await import('./draft')
  const { writeStored, defineKey } = await import('@kow/shared')
  const mirror = (text: string, editedAt: number) =>
    writeStored(defineKey<unknown>(`kownip.bugReports.draft.u${user}.new`, null, (raw) => raw), { text, editedAt, saved: false, context: {} })
  server.drafts.set('new', { id: 'd1', text: 'From the phone', images: [], context: { page: '/', version: '', window: '', browser: '' }, editor: 'phone', edited_at: 2000 })
  mirror('Older here', 1000)
  const older = new DraftKeeper(`u${user}`, 'new')
  older.open()
  await waitFor(() => expect(older.read()).toMatchObject({ ready: true, text: 'From the phone' }))
  mirror('Newer here', 3000)
  const newer = new DraftKeeper(`u${user}`, 'new')
  newer.open()
  await waitFor(() => expect(newer.read()).toMatchObject({ ready: true, text: 'Newer here' }))
  await waitFor(() => expect(draft()?.text).toBe('Newer here'))
})

test('what is typed before the server answers stays, and so does a draft that another device saved', async () => {
  for (const [theirs, kept] of [['', 'Typed at once'], ['From the phone', 'From the phone\nTyped at once']] as const) {
    if (theirs) server.drafts.set('new', { id: 'd', text: theirs, images: [], context: { page: '/phone', version: '', window: '', browser: '' }, editor: 'phone', edited_at: 5 })
    let answer = () => {}
    server.slow = new Promise((resolve) => { answer = resolve })
    app()
    const { dialog, field, send } = await form()
    type(field, 'Typed at once')
    expect(field).toHaveValue('Typed at once')
    expect(send).toBeDisabled()
    await act(async () => { answer() })
    await saved(dialog)
    expect(field).toHaveValue(kept)
    expect(draft()).toMatchObject({ text: kept, ...(theirs && { context: { page: '/phone' } }) })
    cleanup()
    localStorage.clear()
    start()
  }
})

test('sending makes a ticket, clears the draft and offers the ticket', async () => {
  app()
  const { field, send } = await form()
  expect(send).toBeDisabled()
  type(field, 'The poster is blank')
  paste(field, [png()])
  // It waits for the image, and for the text that is not saved yet.
  fireEvent.keyDown(field, { key: 'Enter' })
  expect(server.tickets).toHaveLength(0)
  fireEvent.keyDown(field, { key: 'Enter', metaKey: true })
  fireEvent.keyDown(field, { key: 'Enter', metaKey: true })
  expect(await screen.findByText('Bug report #1 sent.')).toBeInTheDocument()
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(server.tickets).toHaveLength(1)
  expect(server.tickets[0]!.messages[0]).toMatchObject({ text: 'The poster is blank', images: [expect.any(String)] })
  expect(server.sent('POST', '')).toHaveLength(1)
  expect(draft()).toBeUndefined()
  expect(await screen.findByRole('button', { name: 'Report a bug' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Open' }))
  expect(screen.getByLabelText('address')).toHaveTextContent(`/admin/bug-reports/${server.tickets[0]!.id}`)
})

test('a send that fails keeps everything, and the next one sends it', async () => {
  app()
  const { dialog, field, send } = await form()
  type(field, 'Keep all of this')
  paste(field, [png()])
  await saved(dialog)
  server.down = true
  fireEvent.click(send)
  expect(await within(dialog).findByRole('alert')).toHaveTextContent(/^Not sent/)
  expect(field).toHaveValue('Keep all of this')
  expect(within(dialog).getByRole('button', { name: 'Open image 1' })).toBeInTheDocument()
  server.down = false
  fireEvent.click(send)
  expect(await screen.findByText('Bug report #1 sent.')).toBeInTheDocument()
  expect(server.tickets).toHaveLength(1)
})

test('a send whose answer got lost makes one ticket', async () => {
  app()
  const { field, send } = await form()
  type(field, 'Once')
  server.loseAnswer = true
  fireEvent.click(send)
  // The form finds out by itself that the report arrived.
  expect(await screen.findByText('Bug report #1 sent.')).toBeInTheDocument()
  expect(server.tickets).toHaveLength(1)
  expect(draft()).toBeUndefined()
})

test('the button is on every page of an admin, the portal included, and not on sign-in pages or over the player', async () => {
  app('/admin/dashboard')
  expect(await button()).toBeInTheDocument()
  for (const at of ['/login', '/authorize/1', '/watch/5', '/admin/setup']) {
    cleanup()
    app(at)
    await act(async () => { await new Promise((done) => setTimeout(done, 20)) })
    expect(screen.queryByRole('button', { name: /Report a bug/ }), at).toBeNull()
  }
})

test('the button is on the list of reports and not on the page of one, where it would cover Send', async () => {
  app('/admin/bug-reports')
  expect(await button()).toBeInTheDocument()
  cleanup()
  const asked = () => server.calls.filter((call) => call.path.startsWith('/drafts/new')).length
  const before = asked()
  app(`/admin/bug-reports/${'a'.repeat(32)}`)
  // The form behind the button is there once it has asked for the draft.
  await waitFor(() => expect(asked()).toBeGreaterThan(before))
  expect(screen.queryByRole('button', { name: /Report a bug/ })).toBeNull()
})

test('a person who is not an admin has no button, and nothing is asked', async () => {
  start({ is_admin: false })
  app('/')
  await screen.findByRole('button', { name: 'Keyboard shortcuts' })
  expect(screen.queryByRole('button', { name: /Report a bug/ })).toBeNull()
  expect(server.calls.filter((call) => call.path.startsWith('/drafts'))).toHaveLength(0)
})

test('it comes after the `?` button, which the place of both depends on', async () => {
  app('/')
  const help = await screen.findByRole('button', { name: 'Keyboard shortcuts' })
  const bug = await button()
  expect(bug.matches('.kb-help ~ .bug-btn')).toBe(true)
  expect(help.compareDocumentPosition(bug) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  cleanup()
  app('/admin/dashboard')
  expect((await button()).matches('.kb-help ~ .bug-btn')).toBe(false)
})
