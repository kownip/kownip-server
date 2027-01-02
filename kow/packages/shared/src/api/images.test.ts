import { expect, test } from 'vitest'
import { withImageWidth } from './images'

const at = (size: string, file = 'a.jpg') => `https://image.tmdb.org/t/p/${size}/${file}`

test('a moss picture takes its width as a query', () => {
  expect(withImageWidth('/images/1?v=3', 640)).toBe('/images/1?v=3&w=640')
  expect(withImageWidth('https://moss.test/images/1', 640)).toBe('https://moss.test/images/1?w=640')
})

test('an original at TMDB becomes the smallest size that holds the width', () => {
  expect([320, 640, 960, 1280].map((w) => withImageWidth(at('original'), w))).toEqual([at('w300'), at('w780'), at('w1280'), at('w1280')])
  expect(withImageWidth(at('original'), 1920)).toBe(at('original'))
  expect(withImageWidth(at('original', 'logo.png'), 640)).toBe(at('w780', 'logo.png'))
})

test('an address that names a size, a drawing and every other host stay as they are', () => {
  for (const url of [at('w185'), at('original', 'logo.svg'), 'https://artworks.thetvdb.com/original/a.jpg', 'https://tmdb.test/t/p/original/a.jpg']) {
    expect(withImageWidth(url, 320)).toBe(url)
  }
})
