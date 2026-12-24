// Feature map: features/portal-phone.md. The Watch Party page keeps what is typed when the phone turns, each way.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive party-page-turn
const UPRIGHT = { width: 390, height: 844 }
const SIDEWAYS = { width: 844, height: 390 }

export default async function partyPageTurn({ open, app, expect, step, evidence }) {
  const page = await open('admin', { phone: true })
  const field = (name) => page.getByRole('textbox', { name, exact: true })
  const turn = async (size, label) => {
    await page.setViewportSize(size)
    await expect(page.locator('.dk')).toHaveCount(size === SIDEWAYS ? 1 : 0)
    await page.waitForTimeout(500)
    await evidence(page, label)
  }
  step('pt-code: a code typed upright is there sideways, and upright again')
  await page.goto(app('/watch-party'))
  await page.getByRole('button', { name: 'Join with code' }).click()
  await field('Join with a code').fill('ABC123')
  await turn(SIDEWAYS, 'pt-code-sideways')
  await expect(field('Join with a code')).toHaveValue('ABC123')
  await turn(UPRIGHT, 'pt-code-upright')
  await expect(field('Join with a code')).toHaveValue('ABC123')
  await page.getByRole('button', { name: 'Cancel' }).click()

  step('pt-name: a room name typed sideways is there upright, and sideways again')
  await turn(SIDEWAYS, 'pt-name-start')
  await page.getByRole('button', { name: 'Create room' }).click()
  await field('Room name (optional)').fill('Film night')
  await turn(UPRIGHT, 'pt-name-upright')
  await expect(field('Room name (optional)')).toHaveValue('Film night')
  await turn(SIDEWAYS, 'pt-name-sideways')
  await expect(field('Room name (optional)')).toHaveValue('Film night')

  step('pt-room: in the room, the open settings and a typed name are there after a turn and back')
  await page.getByRole('button', { name: 'Create room' }).click()
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await field('Name').fill('Late film')
  await turn(UPRIGHT, 'pt-room-upright')
  await turn(SIDEWAYS, 'pt-room-sideways')
  await expect(field('Name')).toHaveValue('Late film')
}
