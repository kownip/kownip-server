import { describe, expect, it } from 'vitest'
import { adjacentEpisodes, type SeriesEpisodeItem } from './upNext'

const episode = (number: number, ...files: string[]): SeriesEpisodeItem => ({
  id: `e${number}`, series_id: 's', season_number: 1, number, title: `Episode ${number}`, availability: 'available', playable: true,
  files: files.map((id) => ({ id })) as SeriesEpisodeItem['files'],
})

describe('adjacentEpisodes', () => {
  // Episodes 2 and 3 are in one file.
  const items = [episode(1, 'a'), episode(2, 'bc'), episode(3, 'bc'), episode(4, 'd')]
  const around = (id: string) => {
    const { prev, next } = adjacentEpisodes(items, id, 'Show')
    return [prev?.id, next?.id]
  }

  it('passes over an episode in the same file', () => {
    expect(around('e2')).toEqual(['e1', 'e4'])
    expect(around('e3')).toEqual(['e1', 'e4'])
  })

  it('finds the closest one everywhere else', () => {
    expect(around('e1')).toEqual([undefined, 'e2'])
    expect(around('e4')).toEqual(['e3', undefined])
  })

  it('takes an episode that also has a file of its own', () => {
    const { next } = adjacentEpisodes([episode(1, 'ab'), episode(2, 'ab', 'b')], 'e1', 'Show')
    expect(next?.id).toBe('e2')
  })
})
