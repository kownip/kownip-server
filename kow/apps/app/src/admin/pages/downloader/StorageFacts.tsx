import type { UsenetSnapshot } from '../../api/queries/downloader'
import { count } from './downloaderModel'
import { formatBytes } from '../../../bytes'

type DiskState = UsenetSnapshot['cache']['disk']['state']

/** Why nothing is kept on the disk now, while the setting asks for it. */
const DISK_TROUBLE: Partial<Record<DiskState, string>> = {
  no_space: 'Too little free space',
  failed: 'Cannot use the folder. The log says why.',
}

/** The article cache's hit rate, or null before the first read. */
const hitRate = (hits: number, misses: number) => (hits + misses > 0 ? Math.round((hits / (hits + misses)) * 100) : null)

/** How much of a cache level is in use. */
function InUse({ used, capacity, label }: { used: number; capacity: number; label: string }) {
  const full = capacity > 0 ? Math.min(100, (used / capacity) * 100) : 0
  return (
    <>
      {formatBytes(used)} of {formatBytes(capacity)}
      <span className="dlr-meter" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={capacity} aria-valuenow={Math.min(used, capacity)}>
        <span className="dlr-meter-busy" style={{ width: `${full}%` }} />
      </span>
    </>
  )
}

/** What a Usenet downloader keeps: the article cache, which every downloader shares (an article is the same bytes
    whoever fetched it), in memory and below it on the disk, and in download mode its working folder. */
export function StorageFacts({ usenet: u }: { usenet: UsenetSnapshot }) {
  const { used_bytes: used, capacity_bytes: capacity, disk, misses } = u.cache
  const hits = u.cache.hits + disk.hits
  const rateNow = hitRate(hits, misses)
  const trouble = DISK_TROUBLE[disk.state]
  return (
    <div className="dlr-storage">
      <dl className="dlr-facts">
        <div>
          <dt>In memory</dt>
          <dd><InUse used={used} capacity={capacity} label="Article cache in use, memory" /></dd>
        </div>
        <div>
          <dt>On disk</dt>
          <dd>
            {disk.state === 'on'
              ? <InUse used={disk.used_bytes} capacity={disk.capacity_bytes} label="Article cache in use, disk" />
              : <span className="dlr-faint">Off</span>}
            {trouble && <span className="dlr-sub tone-warning">{trouble}</span>}
          </dd>
        </div>
        <div className="dlr-fact-wide">
          <dt>Found in the cache</dt>
          <dd>
            {rateNow == null ? <span className="dlr-faint">No reads yet</span> : `${rateNow}%`}
            {rateNow != null && <span className="dlr-sub">{count(hits)} found · {count(misses)} not</span>}
          </dd>
        </div>
        {u.mode === 'download' && (
          <div className="dlr-fact-wide">
            <dt>Working folder</dt>
            <dd><code className="dlr-path">{u.working_folder}</code></dd>
          </div>
        )}
      </dl>
      <p className="dlr-about">
        Articles that kownip keeps, so that a second read does not ask the provider again. Every downloader shares them.
        Only files that play are kept on disk. The Downloads settings set the size on disk.
      </p>
    </div>
  )
}
