// kow against the shared wire examples. `wire-examples.json` is a copy of moss
// `crates/playback/src/watch_party/wire_examples.json` (one frame per message type of the plan, section 4.1).
// moss parses or builds every example in its own tests; this file holds kow's types, parser and
// builders to the same frames. Change the file in moss first, then re-copy it here.
import { describe, expect, it } from 'vitest'
import examples from './wire-examples.json'
import { helloFrame, parseServer, type ClientMsg, type ServerMsg, type Settings } from './protocol'
import { expectWire } from './testing'

// A new message type in protocol.ts is a type error here until the example file has it too.
const CLIENT: Record<ClientMsg['t'], true> = {
  hello: true, ping: true, play: true, pause: true, seek: true, ready: true, buffering: true, buffered: true,
  in_sync: true, restarting: true, cant_play: true, rejoin_gate: true, report: true, wait_for: true,
  resume_now: true, next_now: true, set_item: true, cancel_next: true, next_decision: true, share: true, share_decision: true,
  invite: true, uninvite: true, kick: true, transfer: true, transfer_acting: true, leave: true, end: true, set_settings: true,
  clear_item: true, away: true, here: true,
  queue_add: true, queue_request: true, request_answer: true, queue_remove: true, queue_move: true,
}
const SERVER: Record<ServerMsg['t'], true> = {
  welcome: true, pong: true, state: true, members: true, resync: true, error: true, join_prompt: true,
  share_prompt: true, taken_over: true, removed: true, ended: true, pending: true,
}

const client = examples.client as Record<string, { t: string }>
const server = examples.server as Record<string, { t: string }>

describe('wire examples', () => {
  it('hold one frame for every message type kow knows, and no other', () => {
    expect(Object.keys(client).sort()).toEqual(Object.keys(CLIENT).sort())
    expect(Object.keys(server).sort()).toEqual(Object.keys(SERVER).sort())
    for (const [name, frame] of [...Object.entries(client), ...Object.entries(server)]) expect(frame.t).toBe(name)
  })

  it('are parsed by parseServer unchanged, on the server side', () => {
    for (const [name, frame] of Object.entries(server)) {
      expect(parseServer(JSON.stringify(frame)), name).toEqual(frame)
    }
  })

  it('give parseServer the room fields by their exact names', () => {
    const msg = parseServer(JSON.stringify(server.state))
    expect(msg?.t).toBe('state')
    const room = (msg as Extract<ServerMsg, { t: 'state' }>).room
    expect(Object.keys(room).sort()).toEqual(Object.keys((server.state as unknown as { room: object }).room).sort())
    expect(room.phase).toBe('waiting')
    expect(room.resume).toBe(true)
    expect(room.up_next).toEqual({ item_id: 'item-3', at: 1793275260000 })
    expect(Object.keys(room.settings).sort()).toEqual(
      ['access', 'auto_next', 'control', 'gate_timeout_ms', 'max_members', 'name', 'queue_adds', 'stall_policy'],
    )
  })

  it('reject a server example with a renamed field', () => {
    const state = structuredClone(server.state) as unknown as { room: Record<string, unknown> }
    delete state.room.position_ms
    state.room.positionMs = 1
    expect(parseServer(JSON.stringify(state))).toBeNull()
    const pong = { ...server.pong, s1: undefined }
    expect(parseServer(JSON.stringify(pong))).toBeNull()
  })

  it('match the hello that kow builds, apart from the device id', () => {
    expectWire(helloFrame('x', 'hlsjs'))
    expect({ ...helloFrame('x', 'hlsjs'), device_id: client.hello && (client.hello as unknown as { device_id: string }).device_id })
      .toEqual(client.hello)
  })

  it('make set_settings a flat patch of Settings fields (the nested form was a bug)', () => {
    const fields: (keyof Settings)[] = ['name', 'control', 'stall_policy', 'auto_next', 'access', 'max_members', 'gate_timeout_ms', 'queue_adds']
    const { t, ...rest } = client.set_settings as unknown as Record<string, unknown>
    expect(t).toBe('set_settings')
    expect(Object.keys(rest).sort()).toEqual([...fields].sort())
    expect(rest).not.toHaveProperty('settings')
  })

  it('are accepted by expectWire, which the sending tests use', () => {
    for (const frame of Object.values(client)) expectWire(frame)
  })
})
