import { describe, expect, test } from 'vitest'
import { clientBrand, clientLines } from './clientBrand'

describe('clientBrand', () => {
  // The names moss records: kow's "kownip Web (<browser>)" and the `Client` header of a Jellyfin app.
  test.each([
    ['kownip Web (Safari)', 'safari'],
    ['kownip Web (Chrome)', 'chrome'],
    ['kownip Web (Firefox)', 'firefox'],
    ['kownip Web (Opera)', 'opera'],
    ['kownip Web (Brave)', 'brave'],
    ['kownip Web (Vivaldi)', 'vivaldi'],
    ['kownip Web (Edge)', null],
    ['kownip Web (Samsung Internet)', null],
    ['kownip Web', null],
    ['kownip iOS', 'apple'],
    ['kownip iPadOS', 'apple'],
    ['kownip tvOS', 'apple'],
    ['Apple TV', 'apple'],
    ['Swiftfin', 'apple'],
    ['Jellyfin Android', 'android'],
    ['Findroid', 'android'],
    ['Jellyfin Android TV', 'android'],
    ['Jellyfin Fire TV', null],
    ['Jellyfin Roku', 'roku'],
    ['Jellyfin for webOS', 'lg'],
    ['LG webOS TV', 'lg'],
    ['Samsung Smart TV', null],
    ['Jellyfin for Tizen', null],
    ['Infuse-Direct', 'infuse'],
    ['Infuse-Library', 'infuse'],
    ['Plezy', null],
    ['Jellyfin Web', 'jellyfin'],
    ['Jellyfin Media Player', 'jellyfin'],
    ['VLC', null],
    ['', null],
    ['   ', null],
  ] as const)('%j is %j', (name, brand) => {
    expect(clientBrand({ client_name: name })).toBe(brand)
  })

  test('a word inside another word is not a brand', () => {
    expect(clientBrand({ client_name: 'Hedge player' })).toBeNull()
    expect(clientBrand({ client_name: 'Biosphere' })).toBeNull()
  })
})

describe('clientLines', () => {
  test('the browser of a kownip Web client comes first, then the app and the version', () => {
    expect(clientLines('kownip Web (Safari)', '0.0.0', 'Unknown Client')).toEqual({ main: 'Safari', sub: 'kownip Web · 0.0.0' })
    expect(clientLines('kownip Web (Samsung Internet)', '', 'Unknown Client')).toEqual({ main: 'Samsung Internet', sub: 'kownip Web' })
  })

  test('another name comes first whole, with its version under it, and an empty name is the placeholder', () => {
    expect(clientLines('Infuse-Direct', '7.8', 'Unknown Client')).toEqual({ main: 'Infuse-Direct', sub: 'Version 7.8' })
    expect(clientLines('kownip Web', '', 'Unknown Client')).toEqual({ main: 'kownip Web', sub: null })
    expect(clientLines('  ', '1.0', 'Not named')).toEqual({ main: 'Not named', sub: 'Version 1.0' })
  })
})
