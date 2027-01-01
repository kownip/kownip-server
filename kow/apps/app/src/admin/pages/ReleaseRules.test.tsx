import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { acquisitionClient } from '../../testAcquisition'

type Limits = { min: number; preferred: number | null; max: number | null }
interface FakeQuality { key: string; name: string; title: string; limits: Limits; defaults: Limits; customized: boolean }
interface FakeProfile { id: string; name: string; items: unknown[]; cutoff: number; upgrade_allowed: boolean; formats: unknown; scores: { format: string; score: number }[]; sizes?: unknown[]; created_at: string; updated_at: string }

const quality = (key: string, name: string, limits: Limits): FakeQuality => ({ key, name, title: name, limits, defaults: limits, customized: false })

/** moss's quality routes, in memory, with the refusals the real ones make. */
function fakeServer() {
  let qualities = [
    quality('sdtv', 'SDTV', { min: 2, preferred: 10, max: 40 }),
    quality('webdl-720p', 'WEBDL-720p', { min: 3, preferred: 15, max: 60 }),
    quality('webdl-1080p', 'WEBDL-1080p', { min: 4, preferred: 30, max: 120 }),
    quality('remux-2160p', 'Remux-2160p', { min: 50, preferred: 250, max: null }),
  ]
  let profiles: FakeProfile[] = [{
    id: 'p-hd', name: 'HD', created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z', cutoff: 1, upgrade_allowed: true, formats: { min: 0, cutoff: 0, min_upgrade: 1 }, scores: [],
    items: [{ qualities: ['sdtv'], allowed: false }, { qualities: ['webdl-1080p'], allowed: true }, { qualities: ['remux-2160p'], allowed: true }],
  }]
  let formats: { id: string; name: string; conditions: Record<string, unknown>[]; created_at: string; updated_at: string }[] = [{
    id: 'f-hdr', name: 'HDR', created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z',
    conditions: [{ type: 'title', pattern: 'HDR10', negate: false, required: false }],
  }]
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  const refuse = (status: number, code: string, details?: unknown) => json(status, { error: { code, message: code, ...(details ? { details } : {}) } })

  const fetcher = vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : {}
    if (path === '/api/v1/admin/qualities') return json(200, { items: qualities })
    const t = path.match(/^\/api\/v1\/admin\/qualities\/([^/]+)\/title$/)
    if (t) {
      const found = qualities.find((x) => x.key === t[1])
      if (!found) return refuse(404, 'not_found')
      const text = String(body.title).trim()
      const next = { ...found, title: text || found.name }
      qualities = qualities.map((x) => (x.key === found.key ? next : x))
      return json(200, next)
    }
    const q = path.match(/^\/api\/v1\/admin\/qualities\/([^/]+)$/)
    if (q) {
      const found = qualities.find((x) => x.key === q[1])
      if (!found) return refuse(404, 'not_found')
      if (method === 'PUT') {
        const next = { ...found, limits: body, customized: JSON.stringify(body) !== JSON.stringify(found.defaults) }
        qualities = qualities.map((x) => (x.key === found.key ? next : x))
        return json(200, next)
      }
      qualities = qualities.map((x) => (x.key === found.key ? { ...x, limits: x.defaults, customized: false } : x))
      return new Response(null, { status: 204 })
    }
    if (path === '/api/v1/admin/custom-formats' && method === 'GET') return json(200, { items: formats })
    if (path === '/api/v1/admin/custom-formats' && method === 'POST') {
      if (formats.some((f) => f.name.toLowerCase() === body.name.toLowerCase())) return refuse(409, 'format_name_taken', { field: 'name' })
      const made = { ...body, id: `f-${formats.length}`, created_at: '2026-01-02T00:00:00Z', updated_at: '2026-01-02T00:00:00Z' }
      formats = [...formats, made]
      return json(201, made)
    }
    const f = path.match(/^\/api\/v1\/admin\/custom-formats\/([^/]+)$/)
    if (f) {
      const found = formats.find((x) => x.id === f[1])
      if (!found) return refuse(404, 'not_found')
      if (method === 'PUT') {
        const next = { ...found, ...body }
        formats = formats.map((x) => (x.id === found.id ? next : x))
        return json(200, next)
      }
      formats = formats.filter((x) => x.id !== found.id)
      profiles = profiles.map((x) => ({ ...x, scores: x.scores.filter((sc) => sc.format !== found.id) }))
      return new Response(null, { status: 204 })
    }
    if (path === '/api/v1/admin/custom-format-tests') {
      const draft = body.format as { conditions: { pattern?: string }[] } | undefined
      const hit = draft?.conditions.some((c) => c.pattern && new RegExp(c.pattern, 'i').test(body.name))
      return json(200, {
        parsed: { title: 'The Movie', year: 2020, quality: 'webdl-1080p', source: 'web-dl', resolution: 1080, modifier: 'none', group: 'GRP', edition: null, languages: [], release_type: null },
        matches: [], draft_matches: Boolean(hit), profiles: [],
      })
    }
    if (path === '/api/v1/admin/quality-profiles' && method === 'GET') return json(200, { items: profiles })
    if (path === '/api/v1/admin/quality-profiles' && method === 'POST') {
      if (profiles.some((p) => p.name.toLowerCase() === body.name.toLowerCase())) return refuse(409, 'profile_name_taken', { field: 'name' })
      const made = { ...body, id: `p-${profiles.length}`, created_at: '2026-01-02T00:00:00Z', updated_at: '2026-01-02T00:00:00Z' }
      profiles = [...profiles, made]
      return json(201, made)
    }
    const file = path.match(/^\/api\/v1\/admin\/rule-files\/(.+)$/)
    if (file) {
      const ids = new URL(url, 'http://test').searchParams.get('ids')?.split(',')
      const pick = <T extends { id: string }>(list: T[]) => list.filter((x) => !ids || ids.includes(x.id)).map((x) => ({ ...x, id: undefined }))
      const lists = file[1] === 'custom-formats' ? { formats: pick(formats) }
        : file[1] === 'quality-profiles' ? { profiles: pick(profiles), formats: [] }
          : { qualities: qualities.map((x) => ({ quality: x.key, title: x.title, ...x.limits })) }
      return json(200, { kownip: file[1], version: 1, ...lists })
    }
    // What moss answers for a kownip file. The translation and the refusals have their tests in moss.
    if (path === '/api/v1/admin/rule-file-readings') {
      let data
      try { data = JSON.parse(body.text) } catch { return json(400, { error: { code: 'invalid_rule_file', message: 'This is not valid JSON.', details: { reason: 'not_json' } } }) }
      const taken = (list: { name: string }[], name: string) => list.some((x) => x.name === name)
      const refs = new Map((data.formats ?? []).map((x: { name: string }, i: number) => [x.name, `file:${i + 1}`]))
      return json(200, {
        kind: body.kind, app: null, needs_app: false, notes: [],
        formats: (data.formats ?? []).map((x: { name: string }) => ({
          ref: refs.get(x.name), name: x.name, state: taken(formats, x.name) ? 'same' : 'new',
          existing_id: formats.find((y) => y.name === x.name)?.id ?? null, guide_id: null, free_name: null, needs_choice: false, source: [], format: x, notes: [],
        })),
        profiles: (data.profiles ?? []).map((x: FakeProfile) => ({
          name: x.name, guide_id: null, notes: [],
          profile: { ...x, name: taken(profiles, x.name) ? `${x.name} (2)` : x.name, scores: x.scores.map((score) => ({ ...score, format: refs.get(score.format) ?? score.format })) },
        })),
        qualities: (data.qualities ?? []).map(({ quality: key, title, ...limits }: { quality: string; title: string } & Limits) => {
          const here = qualities.find((x) => x.key === key)!
          return { quality: key, name: here.name, limits, title, current_limits: here.limits, current_title: here.title, changed: JSON.stringify(limits) !== JSON.stringify(here.limits) || title !== here.title }
        }),
      })
    }
    if (path === '/api/v1/admin/rule-file-imports') {
      const stamp = { created_at: '2026-01-02T00:00:00Z', updated_at: '2026-01-02T00:00:00Z' }
      const ids = new Map<string, string>()
      for (const { ref, format } of body.formats) {
        ids.set(ref, `f-${formats.length}`)
        formats = [...formats, { ...format, id: `f-${formats.length}`, ...stamp }]
      }
      for (const profile of body.profiles) {
        const scores = profile.scores.map((score: { format: string }) => ({ ...score, format: ids.get(score.format) ?? score.format }))
        profiles = [...profiles, { ...profile, scores, id: `p-${profiles.length}`, ...stamp }]
      }
      for (const { quality: key, limits, title } of body.qualities) {
        qualities = qualities.map((x) => (x.key === key ? { ...x, limits: limits ?? x.limits, title: title ?? x.title, customized: JSON.stringify(limits ?? x.limits) !== JSON.stringify(x.defaults) } : x))
      }
      return json(200, { formats: body.formats.length, profiles: body.profiles.length, qualities: body.qualities.length })
    }
    const p = path.match(/^\/api\/v1\/admin\/quality-profiles\/([^/]+)$/)
    if (p) {
      const found = profiles.find((x) => x.id === p[1])
      if (!found) return refuse(404, 'not_found')
      if (method === 'PUT') {
        const next = { ...found, ...body }
        profiles = profiles.map((x) => (x.id === found.id ? next : x))
        return json(200, next)
      }
      if (method === 'DELETE') {
        profiles = profiles.filter((x) => x.id !== found.id)
        return new Response(null, { status: 204 })
      }
      return json(200, found)
    }
    return json(404, {})
  })
  return { fetcher, profiles: () => profiles, qualities: () => qualities, formats: () => formats, setOrigin: (origin: unknown) => { formats = formats.map((x) => ({ ...x, origin })) } }
}

let server: ReturnType<typeof fakeServer>
beforeEach(() => {
  localStorage.clear()
  server = fakeServer()
  vi.stubGlobal('fetch', server.fetcher)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function renderPage(area?: string) {
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(`/requests/${area ?? 'profiles'}`)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

test('adding a profile starts from every quality and saves it worst first', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: /Add Profile/ }))
  const form = await screen.findByRole('form', { name: 'Add Quality Profile' })

  // An empty name is caught here, before any request.
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Profile' }))
  expect((await within(form).findByRole('alert')).textContent).toBe('Give the profile a name.')
  expect(server.profiles()).toHaveLength(1)

  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Anything' } })
  fireEvent.click(within(form).getByRole('checkbox', { name: 'Allow SDTV' }))
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Profile' }))
  await waitFor(() => expect(server.profiles()).toHaveLength(2))

  const made = server.profiles()[1]!
  expect(made.name).toBe('Anything')
  expect((made.items as { qualities: string[] }[])[0]!.qualities).toEqual(['sdtv'])
  expect(made.items).toHaveLength(4)
  expect(made.items[0]).toMatchObject({ allowed: true })
  expect(within(await screen.findByRole('list', { name: 'Quality Profiles' })).getByText('Anything')).toBeTruthy()
})

test('Edit groups swaps the ticks for group tools, and Done editing groups brings them back', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit HD' }))
  const form = await screen.findByRole('form', { name: 'Edit HD' })
  expect(within(form).queryByRole('button', { name: /^Make .* a group$/ })).toBeNull()
  expect(within(form).getByRole('checkbox', { name: 'Allow Remux-2160p' })).toBeTruthy()
  fireEvent.click(within(form).getByRole('button', { name: 'Edit Groups' }))
  expect(within(form).queryByRole('checkbox', { name: 'Allow Remux-2160p' })).toBeNull()
  fireEvent.click(within(form).getByRole('button', { name: 'Make Remux-2160p a group' }))
  expect((within(form).getByLabelText('Group name for Remux-2160p') as HTMLInputElement).value).toBe('Remux-2160p')
  expect(within(form).getByRole('list', { name: 'Qualities in Remux-2160p' })).toBeTruthy()
  fireEvent.click(within(form).getByRole('button', { name: 'Ungroup Remux-2160p' }))
  expect(within(form).queryByRole('list', { name: 'Qualities in Remux-2160p' })).toBeNull()
  fireEvent.click(within(form).getByRole('button', { name: 'Done Editing Groups' }))
  expect(within(form).getByRole('checkbox', { name: 'Allow Remux-2160p' })).toBeTruthy()
})

test('a name another profile has shows beside the Name field', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: /Add Profile/ }))
  const form = await screen.findByRole('form', { name: 'Add Quality Profile' })
  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'hd' } })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Profile' }))
  expect(await within(form).findByText('Another profile has that name.')).toBeTruthy()
  expect(server.profiles()).toHaveLength(1)
})

test('editing keeps the order moss stores: refusing the cutoff moves it, moving an item moves it', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit HD' }))
  const form = await screen.findByRole('form', { name: 'Edit HD' })
  expect(within(form).getByRole('button', { name: 'Upgrade Until: WEBDL-1080p' })).toBeTruthy()

  fireEvent.keyDown(within(form).getByRole('button', { name: 'Move WEBDL-1080p' }), { key: 'ArrowUp' })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(server.profiles()[0]!.items.map((i) => (i as { qualities: string[] }).qualities[0])).toEqual(['sdtv', 'remux-2160p', 'webdl-1080p']))
  // The cutoff stays on WEBDL-1080p: it is now the last (best) item.
  expect(server.profiles()[0]!.cutoff).toBe(2)
})

test('deleting a profile asks first and names it', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit HD' }))
  const form = await screen.findByRole('form', { name: 'Edit HD' })
  fireEvent.click(screen.getByRole('button', { name: 'Delete HD' }))
  expect(server.profiles()).toHaveLength(1)
  const dialog = await screen.findByRole('alertdialog', { name: 'Delete HD?' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(server.profiles()).toHaveLength(0))
  expect(form.isConnected).toBe(false)
})

test('a quality title saves when focus leaves it, and an empty one goes back to the name', async () => {
  renderPage('quality')
  const list = await screen.findByRole('list', { name: 'File Size Limits' })
  const row = within(list).getByText('WEBDL-1080p').closest('li')!
  const field = within(row).getByLabelText('Title for WEBDL-1080p') as HTMLInputElement
  expect(field.value).toBe('WEBDL-1080p')
  fireEvent.change(field, { target: { value: 'Web 1080' } })
  expect(server.qualities()[2]!.title).toBe('WEBDL-1080p')
  fireEvent.blur(field)
  await waitFor(() => expect(server.qualities()[2]!.title).toBe('Web 1080'))
  expect(await within(row).findByText('Saved')).toBeTruthy()

  fireEvent.change(field, { target: { value: '  ' } })
  fireEvent.blur(field)
  await waitFor(() => expect(server.qualities()[2]!.title).toBe('WEBDL-1080p'))
  await waitFor(() => expect(field.value).toBe('WEBDL-1080p'))
})

test('the Quality page no longer says that file naming is not built', async () => {
  renderPage('quality')
  await screen.findByRole('list', { name: 'File Size Limits' })
  expect(screen.queryByText('Not built yet')).not.toBeInTheDocument()
})

test('Reset all asks first, then puts every changed size back', async () => {
  renderPage('quality')
  const list = await screen.findByRole('list', { name: 'File Size Limits' })
  expect(screen.getByRole('button', { name: 'Reset All' })).toHaveProperty('disabled', true)
  for (const name of ['SDTV', 'WEBDL-720p']) {
    const max = within(within(list).getByText(name).closest('li')!).getByLabelText('Maximum')
    fireEvent.change(max, { target: { value: '25' } })
    fireEvent.blur(max)
  }
  await waitFor(() => expect(server.qualities().filter((q) => q.customized)).toHaveLength(2))
  fireEvent.click(await screen.findByRole('button', { name: 'Reset All' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Reset every size?' })
  expect(server.qualities().filter((q) => q.customized)).toHaveLength(2)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Reset All' }))
  await waitFor(() => expect(server.qualities().filter((q) => q.customized)).toHaveLength(0))
})

/** The top dialog: the one opened last. A condition view replaces the format in the format dialog, so its buttons are
    in that dialog's footer. */
const conditionDialog = () => {
  const dialogs = screen.getAllByRole('dialog')
  return within(dialogs[dialogs.length - 1]!)
}

test('adding a format sends its conditions and a name another format has is refused beside the field', async () => {
  renderPage('formats')
  await screen.findByRole('list', { name: 'Custom Formats' })
  fireEvent.click(screen.getByRole('button', { name: /Add Format/ }))
  const form = await screen.findByRole('form', { name: 'Add Custom Format' })

  // The name is checked before any request.
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Format' }))
  expect((await within(form).findByRole('alert')).textContent).toMatch(/name/i)
  expect(server.formats()).toHaveLength(1)

  // The condition is set in its own dialog.
  fireEvent.click(within(form).getByRole('button', { name: 'Edit Condition 1' }))
  fireEvent.change(await conditionDialog().findByLabelText('Pattern'), { target: { value: 'DV' } })
  fireEvent.click(conditionDialog().getByRole('switch', { name: 'Required' }))
  fireEvent.click(conditionDialog().getByRole('button', { name: 'Save' }))
  expect(within(form).getByText('DV')).toBeTruthy()
  expect(within(form).getByText('Required')).toBeTruthy()

  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'hdr' } })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Format' }))
  expect(await within(form).findByText('Another format has that name.')).toBeTruthy()

  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Dolby Vision' } })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Format' }))
  await waitFor(() => expect(server.formats()).toHaveLength(2))
  expect(server.formats()[1]).toMatchObject({ name: 'Dolby Vision', conditions: [{ type: 'title', pattern: 'DV', required: true, negate: false }] })
  expect(within(await screen.findByRole('list', { name: 'Custom Formats' })).getByText('Dolby Vision')).toBeTruthy()
})

const box = () => screen.findByRole('textbox', { name: 'File As JSON' }) as Promise<HTMLTextAreaElement>
/** Pastes a file in the open import dialog and goes on. */
const paste = async (file: unknown) => {
  fireEvent.change(await box(), { target: { value: typeof file === 'string' ? file : JSON.stringify(file) } })
  fireEvent.click(conditionDialog().getByRole('button', { name: 'Continue' }))
}

test('Export shows a format as a file, and Import on the page opens it in the editor with nothing saved', async () => {
  renderPage('formats')
  await screen.findByRole('list', { name: 'Custom Formats' })
  fireEvent.click(screen.getByRole('button', { name: 'Export HDR' }))
  const file = JSON.parse((await box()).value)
  expect(file).toMatchObject({ kownip: 'custom-formats', version: 1, formats: [{ name: 'HDR', conditions: [{ type: 'title', pattern: 'HDR10' }] }] })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Done' }))

  fireEvent.click(screen.getByRole('button', { name: 'Import' }))
  await paste('nope')
  expect((await conditionDialog().findByRole('alert')).textContent).toBe('This is not valid JSON.')
  file.formats[0].name = 'DV'
  await paste(file)
  const form = await screen.findByRole('form', { name: 'Add Custom Format' })
  expect((within(form).getByLabelText('Name') as HTMLInputElement).value).toBe('DV')
  expect(within(form).getByText('HDR10')).toBeTruthy()
  expect(server.formats()).toHaveLength(1)
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Add Format' }))
  await waitFor(() => expect(server.formats().map((f) => f.name)).toEqual(['HDR', 'DV']))
})

test('Import in the editor replaces the format in it', async () => {
  renderPage('formats')
  await screen.findByRole('list', { name: 'Custom Formats' })
  fireEvent.click(screen.getByRole('button', { name: /Add Format/ }))
  const form = await screen.findByRole('form', { name: 'Add Custom Format' })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Import' }))
  await paste({ kownip: 'custom-formats', version: 1, formats: [{ name: 'DV', conditions: [{ type: 'title', pattern: 'dovi' }] }] })
  await waitFor(() => expect((within(form).getByLabelText('Name') as HTMLInputElement).value).toBe('DV'))
  expect(within(form).getByText('dovi')).toBeTruthy()
})

test('the selected formats export together, from the cards and from the table', async () => {
  renderPage('formats')
  await screen.findByRole('list', { name: 'Custom Formats' })
  for (const view of ['Cards', 'Table']) {
    fireEvent.click(screen.getByRole('radio', { name: view }))
    fireEvent.click(screen.getByRole('button', { name: 'Select Mode' }))
    expect(screen.getByRole('button', { name: 'Export' })).toBeDisabled()
    fireEvent.click(screen.getByRole('button', { name: /^Select All/ }))
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    expect(JSON.parse((await box()).value).formats).toHaveLength(1)
    expect(server.fetcher.mock.calls.some(([url]) => String(url).includes('/rule-files/custom-formats?ids=f-hdr'))).toBe(true)
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Done' }))
  }
})

test('a profile exports with its formats, and an import adds both in one request', async () => {
  renderPage('profiles')
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: 'Export HD' }))
  const file = JSON.parse((await box()).value)
  expect(file).toMatchObject({ kownip: 'quality-profiles', profiles: [{ name: 'HD' }] })
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Done' }))

  file.profiles[0].scores = [{ format: 'DV', score: 10 }]
  file.formats = [{ name: 'DV', conditions: [{ type: 'title', pattern: 'dovi' }] }]
  fireEvent.click(screen.getByRole('button', { name: 'Import' }))
  await paste(file)
  // The name is taken here, so the new profile has another one.
  const name = (await screen.findByRole('textbox', { name: 'Name for HD' })) as HTMLInputElement
  expect(name.value).toBe('HD (2)')
  expect(server.profiles()).toHaveLength(1)
  fireEvent.click(conditionDialog().getByRole('button', { name: 'Add 1 quality profile' }))
  await waitFor(() => expect(server.profiles().map((p) => p.name)).toEqual(['HD', 'HD (2)']))
  const made = server.formats().find((f) => f.name === 'DV')!
  expect(server.profiles()[1]!.scores).toEqual([{ format: made.id, score: 10 }])
})

test('an import of quality definitions shows the old and the new values, and Save sets them', async () => {
  renderPage('quality')
  await screen.findByRole('list', { name: 'File Size Limits' })
  fireEvent.click(screen.getByRole('button', { name: 'Export' }))
  const file = JSON.parse((await box()).value)
  expect(file.qualities).toHaveLength(4)
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Done' }))

  fireEvent.click(screen.getByRole('button', { name: 'Import' }))
  await paste({ ...file, qualities: [{ ...file.qualities[0], min: 5, title: 'Old TV' }, file.qualities[1]] })
  const changes = within(await screen.findByRole('list', { name: 'Changes' })).getAllByRole('listitem')
  expect(changes).toHaveLength(1)
  expect(changes[0]!.textContent).toMatch(/SDTV.*Title.*SDTV.*Old TV.*Minimum.*2.*5/)
  expect(server.qualities()[0]!.limits.min).toBe(2)
  fireEvent.click(conditionDialog().getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(server.qualities()[0]).toMatchObject({ title: 'Old TV', limits: { min: 5, preferred: 10, max: 40 } }))
  expect(server.qualities()[1]!.customized).toBe(false)
})

test('deleting a format asks first and says its scores go', async () => {
  renderPage('formats')
  await screen.findByRole('list', { name: 'Custom Formats' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit HDR' }))
  await screen.findByRole('form', { name: 'Edit HDR' })
  fireEvent.click(screen.getByRole('button', { name: 'Delete HDR' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Delete HDR?' })
  expect(within(dialog).getByText(/score in every profile/)).toBeTruthy()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(server.formats()).toHaveLength(0))
})

test('Profiles and Formats show cards first, and each page keeps its own choice of the table', async () => {
  const page = renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('radio', { name: 'Table' }))
  expect(await screen.findByRole('table', { name: 'Quality Profiles' })).toBeInTheDocument()
  page.unmount()
  const formats = renderPage('formats')
  expect(await screen.findByRole('list', { name: 'Custom Formats' })).toBeInTheDocument()
  formats.unmount()
  renderPage()
  expect(await screen.findByRole('table', { name: 'Quality Profiles' })).toBeInTheDocument()
})

test('the profiles table has the facts and the actions of the cards', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('radio', { name: 'Table' }))
  const table = await screen.findByRole('table', { name: 'Quality Profiles' })
  const row = (await within(table).findByText('HD')).closest('tr')!
  const cell = (label: string) => row.querySelector(`td[data-label="${label}"]`)
  expect(cell('Qualities')).toHaveTextContent('Remux-2160p, WEBDL-1080p')
  expect(cell('Upgrade Until')).toHaveTextContent('WEBDL-1080p')
  expect(cell('Upgrades')).toHaveTextContent('On')
  expect(cell('Until Score')).toHaveTextContent('None')
  fireEvent.click(within(row).getByRole('button', { name: 'Actions for HD' }))
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Clone' }))
  await screen.findByRole('form', { name: 'Add Quality Profile' })
  cleanup()
  renderPage()
  fireEvent.click((await screen.findByText('HD')).closest('tr')!)
  await screen.findByRole('form', { name: 'Edit HD' })
})

test('the formats table shows the conditions and the score in each profile', async () => {
  renderPage('formats')
  await screen.findByRole('list', { name: 'Custom Formats' })
  fireEvent.click(screen.getByRole('radio', { name: 'Table' }))
  const table = await screen.findByRole('table', { name: 'Custom Formats' })
  const row = (await within(table).findByText('HDR')).closest('tr')!
  expect(row.querySelector('td[data-label="Conditions"]')).toHaveTextContent('1 · HDR10')
  expect(row.querySelector('td[data-label="In File Name"]')).toHaveTextContent('No')
  expect(row.querySelector('td[data-label="Scores"]')).toHaveTextContent('—')
  fireEvent.click(row)
  await screen.findByRole('form', { name: 'Edit HDR' })
})

test('a format from a guide says so on its card and in the table', async () => {
  server.setOrigin({ guide: 'trash', commit: 'f814e72', date: '2026-12-18', changed: true, newer: true })
  renderPage('formats')
  const card = (await screen.findByRole('button', { name: 'Edit HDR' })).closest('li')!
  for (const words of ['TRaSH Guides', 'changed here', 'a newer version exists']) expect(within(card).getByText(words)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('radio', { name: 'Table' }))
  expect(await screen.findByText('TRaSH Guides, changed here, a newer version exists')).toBeInTheDocument()
})

test('a language condition is a pick, and a release can be tried with the original language of its title', async () => {
  renderPage('formats')
  fireEvent.click(await screen.findByRole('button', { name: 'Edit HDR' }))
  expect(screen.queryByRole('button', { name: /Original Language of the Title/ })).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Add Condition' }))
  fireEvent.click(screen.getByRole('button', { name: 'Language' }))
  expect(screen.getByRole('button', { name: 'Language: Original' })).toBeInTheDocument()
  expect(screen.getByText(/A release that names no language counts as one in that language/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Add' }))
  fireEvent.click(screen.getByRole('button', { name: 'Original Language of the Title: Not Known' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Japanese' }))
  fireEvent.change(screen.getByLabelText('Release Name'), { target: { value: 'The.Movie.2020-GRP' } })
  fireEvent.click(screen.getByRole('button', { name: 'Test' }))
  const tried = () => server.fetcher.mock.calls.filter(([url]) => url === '/api/v1/admin/custom-format-tests')
  await waitFor(() => expect(tried()).toHaveLength(1))
  expect(JSON.parse(String(tried()[0]![1]!.body))).toMatchObject({ original_language: 'Japanese', format: { conditions: [{ type: 'title' }, { type: 'language', value: 'Original' }] } })
})

test('a wrong size in the profile editor stays in the field and is not saved', async () => {
  renderPage()
  await screen.findByRole('list', { name: 'Quality Profiles' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit HD' }))
  const form = await screen.findByRole('form', { name: 'Edit HD' })
  fireEvent.click(within(form).getByRole('button', { name: 'Edit Sizes' }))
  const row = within(within(form).getByRole('list', { name: 'Size Limits of This Profile' })).getByText('SDTV').closest('li')!
  const min = within(row).getByLabelText('Minimum')
  fireEvent.change(min, { target: { value: '99' } })
  fireEvent.blur(min)
  expect(await within(row).findByRole('alert')).toBeTruthy()
  expect(within(row).getByText('Default')).toBeTruthy()
})
