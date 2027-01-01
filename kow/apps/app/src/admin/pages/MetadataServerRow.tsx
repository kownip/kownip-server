import { useEffect, useId, useRef, useState, type CSSProperties } from 'react'
import { DisclosureChevronIcon, Segmented, SettingsRow } from '@kow/shared'
import type { ServerSetting, SettingValue } from '../api/queries/settings'
import { draftOf, OPTION_LABELS, settingLabel } from './settingsModel'

interface Choice {
  id: string
  name: string
  summary: string
  good: string
  limits: string
}

/** What each metadata server is good and bad at, in the order of the choice beside it. The chosen one is marked. */
const CHOICES: Choice[] = [
  {
    id: 'tmdb',
    name: 'TMDB',
    summary: 'Movies and series from The Movie Database.',
    good: 'Posters, backdrops, logos, cast, trailers and ratings, in many languages.',
    limits: 'Series have less detail than in TVDB. Episode order follows TMDB’s own numbering. That order can differ from the order a show aired in.',
  },
  {
    id: 'tvdb',
    name: 'TVDB',
    summary: 'Movies and series from TheTVDB.',
    good: 'Episode order, seasons and specials, numbered as fans number them. Artwork for each season.',
    limits: 'Movies have less data than in TMDB. Every request needs an API key.',
  },
  {
    id: 'hybrid',
    name: 'Hybrid',
    summary: 'Movies from TMDB, series from TVDB.',
    good: 'Each kind of title uses its own server.',
    limits: 'Both keys are required. A title is never looked up on the other server. If one key is missing, titles of that kind get no metadata until the key is added.',
  },
]

interface Props {
  setting: ServerSetting
  saving: boolean
  saved: boolean
  error?: string
  onSave: (key: string, value: SettingValue | null) => void
}

/** The Metadata Server choice. What each server is good at sits inside the row, folded away behind a chevron, with
    its first line half showing and fading out to say there is more. */
export function MetadataServerRow({ setting, saving, saved, error, onSave }: Props) {
  const labelId = useId()
  const moreId = useId()
  const value = draftOf(setting)
  const [open, setOpen] = useState(false)
  // The folded height is fixed; the open height is measured, since the text wraps differently at every width.
  const inner = useRef<HTMLDivElement>(null)
  const [full, setFull] = useState(0)
  useEffect(() => {
    const el = inner.current
    if (!el) return
    const measure = () => setFull(el.scrollHeight)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const watch = new ResizeObserver(measure)
    watch.observe(el)
    return () => watch.disconnect()
  }, [])

  return (
    <SettingsRow
      id={setting.key}
      className="set-provider"
      name={settingLabel(setting.key)}
      nameId={labelId}
      desc={setting.description}
      meta={<code>{setting.key}</code>}
      error={error}
      saved={saved}
      extra={(
        <>
          <div
            className="set-more"
            data-open={open}
            id={moreId}
            style={full ? ({ '--more-h': `${full}px` } as CSSProperties) : undefined}
          >
            <div className="set-more-inner" ref={inner} inert={!open}>
              <ul className="set-choices" aria-label="How Each Metadata Server Works">
                {CHOICES.map((c) => (
                  <li key={c.id} className="set-choice" data-chosen={c.id === value || undefined}>
                    <span className="kow-set-namerow">
                      <span className="kow-set-name">{c.name}</span>
                      {c.id === value && <span className="pill positive">In Use</span>}
                    </span>
                    <span className="kow-set-desc">{c.summary}</span>
                    <span className="kow-set-desc"><strong>Good at:</strong> {c.good}</span>
                    <span className="kow-set-desc"><strong>Keep in mind:</strong> {c.limits}</span>
                  </li>
                ))}
              </ul>
            </div>
          </div>
          <button
            type="button"
            className="set-more-toggle"
            data-material="edge"
            aria-expanded={open}
            aria-controls={moreId}
            aria-label={open ? 'Hide How Each Server Works' : 'Show How Each Server Works'}
            onClick={() => setOpen((o) => !o)}
          >
            <DisclosureChevronIcon />
          </button>
        </>
      )}
    >
      <Segmented
        label={settingLabel(setting.key)}
        options={setting.options ?? CHOICES.map((c) => c.id)}
        labels={OPTION_LABELS[setting.key]}
        value={value}
        disabled={saving || !setting.writable}
        onChange={(next) => onSave(setting.key, next)}
      />
    </SettingsRow>
  )
}
