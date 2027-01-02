import { cleanup, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { afterEach, describe, expect, it } from 'vitest'
import { isGoneUser, ItemLink, itemHref, PersonAvatarLink, PersonNameLink } from './PersonTitleLinks'

afterEach(cleanup)

const ann = { id: 'u1', name: 'Ann Lee' }

const row = (user: { id: string; name: string }, item: Parameters<typeof ItemLink>[0]['item'], label: string) =>
  render(
    <MemoryRouter>
      <PersonAvatarLink user={user} />
      <PersonNameLink user={user} />
      <ItemLink item={item}>{label}</ItemLink>
    </MemoryRouter>,
  )

describe('PersonTitleLinks', () => {
  it('links the picture and the name to the person, and a movie to its page, as separate links', () => {
    row(ann, { id: 'm1', kind: 'movie' }, 'Heat (1995)')
    const links = screen.getAllByRole('link')
    expect(links).toHaveLength(3)
    expect(screen.getAllByRole('link', { name: 'Ann Lee' }).map((a) => a.getAttribute('href'))).toEqual(['/admin/users/u1', '/admin/users/u1'])
    expect(screen.getByRole('link', { name: 'Heat (1995)' })).toHaveAttribute('href', '/title/m1')
    for (const a of links) expect(a.querySelector('a')).toBeNull()
  })

  it('links an episode to its show at that episode', () => {
    expect(itemHref({ id: 'e9', kind: 'episode', series_id: 's 1' })).toEqual({ to: '/title/s%201?episode=e9' })
    row(ann, { id: 'e9', kind: 'episode', series_id: 's1' }, 'Lost S1E1')
    expect(screen.getByRole('link', { name: 'Lost S1E1' })).toHaveAttribute('href', '/title/s1?episode=e9')
  })

  it('leaves a deleted user and a title that cannot be linked as plain text', () => {
    expect(isGoneUser({ id: 'u9', name: 'u9' })).toBe(true)
    row({ id: 'u9', name: 'u9' }, { id: 'e9', kind: 'episode' }, 'Lost S1E1')
    expect(screen.queryAllByRole('link')).toHaveLength(0)
    expect(document.body).toHaveTextContent('u9Lost S1E1')
  })
})
