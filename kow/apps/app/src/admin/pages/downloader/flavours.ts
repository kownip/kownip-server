/* What each kind of kownip downloader has: its name and the sections of its settings. A downloader's
   kind and mode are set when it is made and never change, so this table decides what its screens show. No React here. */
import { modeOf, type Downloader, type DownloaderMode } from '../../api/queries/downloader'

/** The sections of a downloader's settings, in the order of the rail. */
export type SectionId = 'general' | 'accounts' | 'downloads' | 'streaming' | 'routing'

export type FlavourId = `${Downloader['kind']}_${DownloaderMode}`

interface Flavour {
  /** The kind and mode in a few words, for the Clients list and the page's title. */
  label: string
  sections: SectionId[]
}

export const FLAVOURS: Record<FlavourId, Flavour> = {
  usenet_download: { label: 'Usenet Download', sections: ['general', 'accounts', 'downloads', 'routing'] },
  usenet_on_demand: { label: 'Usenet on Demand', sections: ['general', 'accounts', 'streaming', 'routing'] },
  torrent_download: { label: 'Torrent Download', sections: ['general', 'downloads', 'routing'] },
  torrent_on_demand: { label: 'Torrent on Demand', sections: ['general', 'routing'] },
}

export const SECTION_LABELS: Record<SectionId, string> = {
  general: 'General', accounts: 'Accounts', downloads: 'Downloads', streaming: 'Streaming', routing: 'Routing',
}

export const flavourOf = (client: Pick<Downloader, 'kind' | 'mode'>): Flavour => FLAVOURS[`${client.kind}_${modeOf(client)}`]

/** The kind to show under a downloader's name, or nothing when the name already says it (a new one is named after its
    kind). */
export function kindBesideName(client: Pick<Downloader, 'name' | 'kind' | 'mode'>): string | undefined {
  const { label } = flavourOf(client)
  return client.name.trim() === label ? undefined : label
}

/** A downloader in download mode can be paused and limited; one on demand cannot (a pause would hold playback). */
export const hasControls = (client: Pick<Downloader, 'mode'>) => modeOf(client) === 'download'
