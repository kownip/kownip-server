import { Drawer, usePhoneLayout } from '@kow/shared'
import type { Grab } from '../../api/queries/downloads'
import { useIndexers } from '../../api/queries/indexers'
import type { ReactNode } from 'react'
import './GrabDetails.css'
import { AppLink } from '../../router'
import { episodeHref, episodeLabel, targetTitle, titleHref } from './queueModel'
import { momentText } from '../../dates'
import { formatBytes } from '../../../bytes'

/** One name and its value: the name right-aligned in its column, as Sonarr's details. */
export function Fact({ term, children }: { term: string; children: ReactNode }) {
  return <div className="dl-fact"><dt>{term}</dt><dd>{children}</dd></div>
}

/** The host name of a URL (`nzbgeek.info`), or the URL itself when it does not parse. */
const urlHost = (url: string) => {
  try {
    return new URL(url).host || url
  } catch {
    return url
  }
}

/** The release's indexer, and the release's page on it when kownip knows that. */
export function IndexerFacts({ indexerId, title, url }: { indexerId: string | null; title: string; url: string | null }) {
  const indexers = useIndexers().data?.items ?? []
  const indexer = indexerId ? indexers.find((i) => i.id === indexerId)?.name ?? 'A deleted indexer' : null
  return (
    <>
      {indexer && <Fact term="Indexer">{indexer}</Fact>}
      {url && (
        <Fact term="Indexer page">
          <a href={url} target="_blank" rel="noopener noreferrer" aria-label={`Open ${title} on ${indexer ?? "the indexer's page"}`}>{urlHost(url)}</a>
        </Fact>
      )}
    </>
  )
}

/** `+1200`, `-50`, `0`. */
const signed = (n: number) => (n > 0 ? `+${n}` : String(n))

/** What kownip knows about one finished download, as Sonarr's history details: the release, where it came from, what
    it matched, and what happened to it. Opened by the info button at the end of a History row, or by a tap on the row on a
    phone, where it is a bottom sheet. */
export function GrabDetails({ grab, result, onClose }: { grab: Grab; result: { label: string; tone: string }; onClose: () => void }) {
  const phone = usePhoneLayout()
  const href = episodeHref(grab.target) ?? titleHref(grab.target)
  const episode = episodeLabel(grab.target)
  const title = `${targetTitle(grab)}${episode ? ` · ${episode.main}` : ''}`
  const score = grab.custom_formats.reduce((sum, f) => sum + f.score, 0)
  return (
    <Drawer title="Download Details" variant={phone ? 'bottom' : 'modal'} className="acq-form-modal dl-details" onClose={onClose}
      footer={phone ? undefined : <button type="button" className="btn" onClick={onClose}>Close</button>}>
      <dl className="dl-facts" aria-label="Download details">
        <Fact term="Release">{grab.release_title}</Fact>
        <Fact term="Title">{href ? <AppLink to={href} state={{ collapseHero: episodeHref(grab.target) !== null }}>{title}</AppLink> : title}</Fact>
        <Fact term="Result"><span className={`pill ${result.tone}`}>{result.label}</span>{grab.message && <span className="dl-fact-note">{grab.message}</span>}</Fact>
        <IndexerFacts indexerId={grab.indexer_id} title={grab.release_title} url={grab.info_url} />
        <Fact term="Quality"><span className="pill neutral">{grab.quality_name ?? grab.quality ?? 'Unknown'}</span></Fact>
        {grab.custom_formats.length > 0 && (
          <Fact term="Custom formats">
            {grab.custom_formats.map((f) => <span key={f.name} className={`pill ${f.score < 0 ? 'negative' : 'positive'}`}>{f.name} {signed(f.score)}</span>)}
            <span className="dl-fact-note">Score {signed(score)}</span>
          </Fact>
        )}
        {grab.languages.length > 0 && <Fact term="Languages">{grab.languages.map((l) => <span key={l} className="pill neutral">{l}</span>)}</Fact>}
        {grab.size != null && <Fact term="Size">{formatBytes(grab.size)}</Fact>}
        <Fact term="Download client">{grab.client_name}</Fact>
        <Fact term="Protocol"><span className="pill neutral">{grab.protocol === 'usenet' ? 'Usenet' : 'Torrent'}</span></Fact>
        <Fact term="Grabbed">{momentText(grab.created_at)}</Fact>
        <Fact term="Last change">{momentText(grab.updated_at)}</Fact>
        <Fact term="Grab ID"><code>{grab.id}</code></Fact>
      </dl>
    </Drawer>
  )
}
