// Actions a person does in Watch Party: sign in, start a room, join it, use the player.
import { expect, type BrowserContext, type Page } from '@playwright/test'
import type { Movie, TestUser } from './api'
import { servers } from './env'
import { readPosition } from './measure'

export interface Peer {
  user: TestUser
  context: BrowserContext
  page: Page
}

/** The app's address with a hash route, e.g. appUrl('/title/42'). */
export const appUrl = (route = '/') => `${servers().appUrl}/app/#${route}`

/** Signs in through the API: the cookie lands in the browser context, as a login form would leave it. */
export async function signIn(context: BrowserContext, user: TestUser): Promise<void> {
  const res = await context.request.post(`${servers().appUrl}/api/v1/auth/login`, { data: { username: user.username, password: user.password } })
  expect(res.ok(), `sign-in as ${user.username}`).toBeTruthy()
}

/** The player's controls hide until the pointer moves. */
export async function reveal(page: Page): Promise<void> {
  for (let i = 0; i < 4; i++) {
    await page.mouse.move(500 + i * 40, 400 + i * 10)
    await page.waitForTimeout(100)
  }
}

export async function press(page: Page, name: string): Promise<void> {
  await reveal(page)
  await page.getByRole('button', { name, exact: true }).click()
}

/** The host starts a room with no title, on the Watch Party page (the header menu only opens it). Returns the room's id and join code. */
export async function createRoom(host: Peer): Promise<{ id: string; code: string }> {
  const { page } = host
  await page.goto(appUrl('/watch-party'))
  await page.getByRole('button', { name: 'Create room' }).click()
  await page.getByRole('button', { name: 'Create room' }).click()
  await expect(page.getByRole('button', { name: /^Watch Party, / }).first()).toBeVisible()
  const res = await host.context.request.get(`${servers().appUrl}/api/v1/watch-party/rooms/current`)
  expect(res.ok()).toBeTruthy()
  const room = (await res.json()) as { id: string; code: string }
  return { id: room.id, code: room.code }
}

/** The host starts a room, then plays the title: that gives the room its title. A person alone is ready at once, so it plays
    by itself; the host pauses it, so that a test starts from a paused room. Returns the room's id and join code. */
export async function startRoom(host: Peer, movie: Movie): Promise<{ id: string; code: string }> {
  const { page } = host
  const room = await createRoom(host)
  await page.goto(appUrl(`/title/${movie.id}`))
  await page.getByRole('button', { name: /^Play/ }).first().click()
  await waitForPlayer(page)
  await expect.poll(async () => (await readPosition(page))?.paused, { timeout: 15_000, message: 'the first title plays by itself' }).toBe(false)
  await press(page, 'Pause')
  await expect.poll(async () => (await readPosition(page))?.paused, { timeout: 5000 }).toBe(true)
  return room
}

export async function waitForPlayer(page: Page): Promise<void> {
  await expect.poll(() => readPosition(page).then((r) => r !== null), { timeout: 30_000, message: 'the player opens' }).toBe(true)
  await expect(page.locator('.pl[data-failed]'), 'the player reports a playback error').toHaveCount(0, { timeout: 4000 })
}

/** The clock takes its last samples a second apart for five seconds after it is set; measure after this. */
export const CLOCK_SETTLE_MS = 9000

/** The guest opens the room's link and presses "Join room". The player opens on its own. */
export async function joinByCode(guest: Peer, code: string): Promise<void> {
  await guest.page.goto(appUrl(`/watch-party/${code}`))
  await guest.page.getByRole('button', { name: 'Join room' }).click()
  await waitForPlayer(guest.page)
}

/** The guest picks the room from the list on the Watch Party page. */
export async function joinFromList(guest: Peer, host: Peer): Promise<void> {
  const { page } = guest
  await page.goto(appUrl('/watch-party'))
  // The list names a room by its own name, and the server picks that name.
  const res = await guest.context.request.get(`${servers().appUrl}/api/v1/watch-party/rooms`)
  const { items } = (await res.json()) as { items: { name: string; host: { name: string } }[] }
  const room = items.find((r) => r.host.name === host.user.username)
  expect(room, "the host's room is in the list").toBeTruthy()
  await page.getByRole('region', { name: 'Rooms You Can Join' }).getByRole('button', { name: `Join ${room!.name}`, exact: true }).click()
  await waitForPlayer(page)
}

/** A member with no player open joins the room's title from the header pill. */
export async function joinFromPill(guest: Peer): Promise<void> {
  await guest.page.locator('.wp-pill').getByRole('button', { name: 'Join' }).click()
  await waitForPlayer(guest.page)
}

/** The members, from the room's panel: the name, and ", <mark>" for any mark but In sync. The panel opens for the read, if it is closed. */
export async function strip(page: Page): Promise<string[]> {
  const list = page.getByRole('list', { name: 'Members' })
  const wasOpen = (await list.count()) > 0
  if (!wasOpen) await openWidget(page)
  const rows = await list.locator('.wp-member').evaluateAll((els) => els.map((e) => {
    const name = e.querySelector('.wp-name')?.textContent ?? ''
    const mark = e.querySelector('.wp-state-text')?.textContent ?? ''
    return mark && mark !== 'In sync' ? `${name}, ${mark}` : name
  }))
  if (!wasOpen) await closeRoom(page)
  return rows
}

export async function openWidget(page: Page): Promise<void> {
  await reveal(page)
  await page.getByRole('button', { name: /^Watch Party/ }).first().click()
}

/** Opens Room Settings in the room's panel. The name is exact: the player has a "Playback settings" button. */
export async function openRoomSettings(page: Page): Promise<void> {
  await openWidget(page)
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
}

/** Closes the room's panel from any of its pages: Escape goes up one page, then closes. */
export async function closeRoom(page: Page): Promise<void> {
  const queue = page.getByRole('region', { name: 'Queue' })
  while (await page.getByRole('button', { name: 'Back', exact: true }).and(page.locator('.wp-pop button, .drawer button')).count()) await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  await expect(queue).toHaveCount(0)
}

/** The host sets "Who Controls Playback" in the room settings: a value row that opens a menu of the choices. */
export async function setControl(page: Page, who: 'Everyone' | 'Host only'): Promise<void> {
  await openRoomSettings(page)
  await page.getByRole('button', { name: 'Playback', exact: true }).click()
  const settings = page.getByRole('region', { name: 'Playback' })
  await settings.getByRole('button', { name: /^Who Controls Playback: / }).click()
  await page.getByRole('menuitemradio', { name: who }).click()
  await expect(settings.getByRole('button', { name: `Who Controls Playback: ${who}` })).toBeVisible()
  await closeRoom(page)
}

/** Presses a player button and returns the time of the click (the controls are revealed first, so that wait is not counted). */
export async function pressAt(page: Page, name: string): Promise<number> {
  await reveal(page)
  const at = Date.now()
  // Inside the player: a title page behind a corner player has a Play button of its own.
  await page.locator('.pl').getByRole('button', { name, exact: true }).click()
  return at
}

/** A host and a guest in one room, both with the player open and the clocks settled. */
export async function roomOfTwo(host: Peer, guest: Peer, movie: Movie): Promise<{ id: string; code: string }> {
  const room = await startRoom(host, movie)
  await joinByCode(guest, room.code)
  await expect.poll(() => strip(host.page), { message: 'the host sees both members' }).toHaveLength(2)
  await host.page.waitForTimeout(CLOCK_SETTLE_MS)
  return room
}

/** Click on the seek bar at `fraction` of its width. */
export async function seekTo(page: Page, fraction: number): Promise<void> {
  await reveal(page)
  const box = await page.locator('.pl-track').boundingBox()
  if (!box) throw new Error('no seek bar')
  await page.mouse.click(box.x + box.width * fraction, box.y + box.height / 2)
}

/** Gives up the signed-in user's room, if any (moss has no REST call for it: the socket's `leave`). The data copy can hold
    a room the admin is a member of, and a member's page enters its room by itself. */
export async function leaveCurrentRoom(page: Page): Promise<void> {
  const current = () => page.context().request.get(`${servers().appUrl}/api/v1/watch-party/rooms/current`)
  const frames: string[] = []
  for (let attempt = 0; attempt < 4; attempt++) {
    const res = await current()
    if (!res.ok()) return
    const { id } = (await res.json()) as { id: string }
    if (!page.url().startsWith(servers().appUrl)) await page.goto(`${servers().appUrl}/app/config.json`)
    // `leave`, then `end` for a host (a plain member gets not_allowed for `end`, which does no harm).
    frames.push(...await page.evaluate(async (roomId) => {
      const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/v1/watch-party/rooms/${encodeURIComponent(roomId)}/ws`)
      const got: string[] = []
      await new Promise<void>((done) => {
        ws.onopen = () => ws.send(JSON.stringify({ t: 'hello', device_id: 'e2e-cleanup', caps: { rate: false }, engine: 'native' }))
        ws.onmessage = (e) => {
          got.push(String(e.data).slice(0, 120))
          if (got.length === 1) { ws.send(JSON.stringify({ t: 'leave' })); ws.send(JSON.stringify({ t: 'end' })) }
        }
        ws.onclose = () => done()
        ws.onerror = () => done()
        setTimeout(() => { ws.close(); done() }, 3000)
      })
      return got
    }, id))
    try {
      await expect.poll(async () => (await current()).status(), { timeout: 5000 }).toBe(404)
      return
    } catch { /* try again */ }
  }
  throw new Error(`the user is still in a room (frames: ${frames.join(' | ')})`)
}
