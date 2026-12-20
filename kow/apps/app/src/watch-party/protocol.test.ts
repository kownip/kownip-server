import { describe, expect, it } from 'vitest'
import { helloFrame, parseServer } from './protocol'

const room = {
  rev: 3,
  name: 'r',
  item_id: 1,
  file_id: 2,
  phase: 'paused',
  position_ms: 0,
  anchor: 0,
  settings: {},
  host: 1,
  waiting_on: [], queue: [], requests: [], suggested: [],
}
const member = { id: 1, user_id: 1, name: 'a', connected: true, watching: true, gate: 'normal', stalled: false, own_access: true }
const p = (o: unknown) => parseServer(JSON.stringify(o))

describe('parseServer', () => {

  it('rejects malformed messages', () => {
    expect(p({ t: 'welcome', member_id: 1, user_id: 1, server_now: 5 })).toBeNull()
    expect(p({ t: 'welcome', member_id: 1, user_id: 1, server_now: 5, room: { ...room, phase: 'x' } })).toBeNull()
    expect(p({ t: 'welcome', member_id: 1, server_now: 5, room })).toBeNull() // the page finds its person by user id
    expect(p({ t: 'pong', c0: 1, s1: 2 })).toBeNull()
    expect(p({ t: 'pong', c0: 'a', s1: 2, s2: 3 })).toBeNull()
    expect(p({ t: 'state', room: null })).toBeNull()
    expect(p({ t: 'members', members: [{ id: 1, gate: 'bad' }] })).toBeNull()
    expect(p({ t: 'join_prompt', user_ids: [member] })).toBeNull() // moss sends user ids
    expect(p({ t: 'error' })).toBeNull()
    expect(p({ t: 'share_prompt', kind: 'x', users: [], item_id: 1, shareable: true })).toBeNull()
    expect(p({ t: 'share_prompt', kind: 'join', users: [{ id: 'u9' }], item_id: 1, shareable: true })).toBeNull()
    expect(p({ t: 'share_prompt', kind: 'join', users: [5], item_id: 1, shareable: true })).toBeNull()
    expect(p({ t: 'state', room: { ...room, changed_by: {} } })).toBeNull()
    expect(p({ t: 'state', room: { ...room, changed_by_device: {} } })).toBeNull()
    expect(p({ t: 'removed' })).toBeNull()
    expect(p({ t: 'ended', reason: 5 })).toBeNull()
  })

  it('returns null for unknown types and bad text', () => {
    expect(p({ t: 'nope' })).toBeNull()
    expect(p({ x: 1 })).toBeNull()
    expect(p([1])).toBeNull()
    expect(p(null)).toBeNull()
    expect(parseServer('not json')).toBeNull()
    expect(parseServer('')).toBeNull()
  })
})

describe('helloFrame', () => {
  it('names the engine and offers no rate control', () => {
    expect(helloFrame('d1', 'hlsjs')).toEqual({ t: 'hello', device_id: 'd1', caps: { rate: false }, engine: 'hls.js' })
    expect(helloFrame('d1', 'native')).toEqual({ t: 'hello', device_id: 'd1', caps: { rate: false }, engine: 'native' })
  })
})
