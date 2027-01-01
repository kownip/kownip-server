import type { DelayProfile, DelayProfileInput } from '../../api/queries/delays'

/** The longest delay moss takes: 30 days. */
export const MAX_DELAY_MINUTES = 30 * 24 * 60
/** The highest custom format score moss takes. */
export const MAX_SCORE = 1_000_000

export interface ProtocolChoice {
  label: string
  value: Pick<DelayProfileInput, 'enable_usenet' | 'enable_torrent' | 'preferred_protocol'>
}

const ANY: ProtocolChoice = { label: 'No Preference', value: { enable_usenet: true, enable_torrent: true, preferred_protocol: null } }

/** The three protocol fields of a delay profile as one choice, as Sonarr shows them. */
export const PROTOCOL_CHOICES: ProtocolChoice[] = [
  ANY,
  { label: 'Prefer Usenet', value: { enable_usenet: true, enable_torrent: true, preferred_protocol: 'usenet' } },
  { label: 'Prefer Torrents', value: { enable_usenet: true, enable_torrent: true, preferred_protocol: 'torrent' } },
  { label: 'Only Usenet', value: { enable_usenet: true, enable_torrent: false, preferred_protocol: null } },
  { label: 'Only Torrents', value: { enable_usenet: false, enable_torrent: true, preferred_protocol: null } },
]

/** The choice a profile holds. With one protocol off, the preference says nothing more. */
export function protocolChoice(p: Pick<DelayProfile, 'enable_usenet' | 'enable_torrent' | 'preferred_protocol'>): ProtocolChoice {
  const both = p.enable_usenet && p.enable_torrent
  return PROTOCOL_CHOICES.find(({ value }) =>
    value.enable_usenet === p.enable_usenet && value.enable_torrent === p.enable_torrent && (!both || value.preferred_protocol === p.preferred_protocol)) ?? ANY
}
