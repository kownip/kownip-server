import { Drawer, usePhoneLayout } from '@kow/shared'
import type { useBlocklist } from '../../api/queries/downloads'
import { Fact, IndexerFacts } from './GrabDetails'
import { momentText } from '../../dates'

export type Blocked = NonNullable<ReturnType<typeof useBlocklist>['data']>['items'][number]

/** One blocklist entry in full, with its Remove button. Opened by a tap on the row on a phone, as a bottom sheet. */
export function BlockedDetails({ entry, onRemove, onClose }: { entry: Blocked; onRemove: (from: HTMLButtonElement) => void; onClose: () => void }) {
  const phone = usePhoneLayout()
  return (
    <Drawer title="Blocked Release" variant={phone ? 'bottom' : 'modal'} className="acq-form-modal dl-details" onClose={onClose}
      footer={(
        <>
          {!phone && <button type="button" className="btn" onClick={onClose}>Close</button>}
          <button type="button" className="btn danger" onClick={(e) => onRemove(e.currentTarget)}>Remove from blocklist</button>
        </>
      )}>
      <dl className="dl-facts" aria-label="Blocked release">
        <Fact term="Release">{entry.release_title}</Fact>
        <Fact term="Reason">{entry.reason}</Fact>
        <IndexerFacts indexerId={entry.indexer_id} title={entry.release_title} url={entry.info_url} />
        <Fact term="Protocol"><span className="pill neutral">{entry.protocol === 'usenet' ? 'Usenet' : 'Torrent'}</span></Fact>
        <Fact term="Added">{momentText(entry.created_at)}</Fact>
      </dl>
    </Drawer>
  )
}
