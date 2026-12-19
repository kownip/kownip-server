import { use, useEffect, useState, type HTMLAttributes, type ReactNode, type Ref } from 'react'
import { FolderLabels } from './FolderTabs'
import { Surface } from './Surface'
import { tabPanelId } from './Tabs'
import './Settings.css'

/* The parts of a settings page, shared by Preferences and the admin portal: an area (one tab's body), sections in it
   (a short intro beside the settings), groups of rows on a panel, and the rows. */

/** How long the old body takes to fade out before the new one is drawn; keep in step with `--dur-fast`. */
export const SETTINGS_FADE_MS = 150

/** Without `matchMedia` (jsdom) there is no animation to wait for. */
const calmMotion = () => typeof window.matchMedia !== 'function'

/** One tab's body. When `area` changes, the old body fades out, the new one is drawn while the area is clear, and it
    fades in with a small rise (reduced motion: only the fade). A newer choice before the swap restarts the wait.
    `children` draws the area it is given, which is the old one while it fades out. With `tab`, this is that
    tab's tabpanel (see Tabs). */
export function SettingsArea({ area, tab, children }: { area: string; tab?: string; children: (area: string) => ReactNode }) {
  const calm = calmMotion()
  const [drawn, setDrawn] = useState(area)
  if (calm && drawn !== area) setDrawn(area)
  useEffect(() => {
    if (calm || area === drawn) return
    const id = window.setTimeout(() => setDrawn(area), SETTINGS_FADE_MS)
    return () => window.clearTimeout(id)
  }, [area, drawn, calm])
  const body = calm ? area : drawn
  return (
    <div
      className="kow-set-fade"
      data-leaving={body !== area || undefined}
      role={tab ? 'tabpanel' : undefined}
      id={tab ? tabPanelId(tab) : undefined}
      aria-labelledby={tab ? `tab-${tab}` : undefined}
    >
      <div key={body} className="kow-set-area">{children(body)}</div>
    </div>
  )
}

/** A section of an area: the intro (a title and what the section is for) beside its content. The intro is sticky
    inside its own section, so two intros never overlap. `lead` spans both columns above them; `note` sits in the intro
    under `about`. In a folder (FolderTabs) a title that repeats a tab's label is for screen readers only. */
export function SettingsSection({ title, about, lead, note, className, children, ref, ...rest }: Omit<HTMLAttributes<HTMLElement>, 'title'> & {
  title: ReactNode
  about: ReactNode
  lead?: ReactNode
  note?: ReactNode
  ref?: Ref<HTMLElement>
}) {
  const inFolder = use(FolderLabels)
  return (
    <section ref={ref} className={className ? `kow-set-section ${className}` : 'kow-set-section'} {...rest}>
      {lead && <div className="kow-set-lead">{lead}</div>}
      <div className="kow-set-intro">
        <h2 data-in-tab={typeof title === 'string' && inFolder.includes(title) ? '' : undefined}>{title}</h2>
        <p>{about}</p>
        {note}
      </div>
      <div className="kow-set-body">{children}</div>
    </section>
  )
}

/** A group of rows on one panel, with an optional heading. `children` are SettingsRows. */
export function SettingsGroup({ title, label, children }: { title?: ReactNode; label?: string; children: ReactNode }) {
  return (
    <div className="kow-set-group">
      {title && <h3 className="kow-set-group-title">{title}</h3>}
      <Surface variant="panel" className="kow-set-panel">
        <ul className="kow-set-rows" aria-label={label}>{children}</ul>
      </Surface>
    </div>
  )
}

export type SettingsTone = 'planned' | 'advanced'

/** One setting: its name, what it does, and its control.
    - `id` marks the row (`data-setting`), so a link from search can find it (useSettingSpotlight).
    - `tag` is a small label after the name; `tone` changes how the name reads: `planned` (not built yet) is muted,
      `advanced` is smaller and italic. `badge` goes after the tag (a pill with a state).
    - `details` are more lines under the description; `meta` is the faint line under them.
    - `saved` reserves the "Saved" stamp under the control (true shows it). It takes no height.
    - `extra` spans the whole row under the text and the control.
    - `icon` sits before the text, centred on it (a person's Avatar, a poster). */
export function SettingsRow({ id, icon, name, nameId, desc, tag, tone, badge, details, meta, metaId, error, saved, extra, className, children }: {
  id?: string
  icon?: ReactNode
  name: ReactNode
  nameId?: string
  desc?: ReactNode
  tag?: ReactNode
  tone?: SettingsTone
  badge?: ReactNode
  details?: ReactNode
  meta?: ReactNode
  metaId?: string
  error?: ReactNode
  saved?: boolean
  extra?: ReactNode
  className?: string
  children?: ReactNode
}) {
  return (
    <li className={className ? `kow-set-row ${className}` : 'kow-set-row'} data-setting={id} data-tone={tone} data-icon={icon ? '' : undefined}>
      {icon && <div className="kow-set-icon">{icon}</div>}
      <div className="kow-set-text">
        <span className="kow-set-namerow">
          <span className="kow-set-name" id={nameId}>{name}</span>
          {tag && <span className="kow-set-tag">{tag}</span>}
          {badge}
        </span>
        {desc && <span className="kow-set-desc">{desc}</span>}
        {details}
        {meta && <span className="kow-set-meta" id={metaId}>{meta}</span>}
        {error && <span className="kow-set-error" role="alert">{error}</span>}
      </div>
      {(children || saved !== undefined) && (
        <div className="kow-set-control">
          {children}
          {saved !== undefined && <span className="kow-set-stamp" role="status">{saved ? 'Saved' : ''}</span>}
        </div>
      )}
      {extra && <div className="kow-set-extra">{extra}</div>}
    </li>
  )
}

/** A short line in place of a section's rows when it has none. */
export function SettingsEmpty({ children }: { children: ReactNode }) {
  return <p className="kow-set-empty">{children}</p>
}

/** A written description: `**bold**` becomes <strong>, `_italic_` becomes <em>, and line breaks are kept. Only for
    text written in the app; a server's text can hold underscores that are not italics. */
export function MarkedText({ text }: { text: string }) {
  return (
    <span className="kow-set-marked">
      {text.split(/(\*\*.+?\*\*|_.+?_)/).map((part, i) => {
        if (part.startsWith('**') && part.endsWith('**')) return <strong key={i}>{part.slice(2, -2)}</strong>
        if (part.startsWith('_') && part.endsWith('_')) return <em key={i}>{part.slice(1, -1)}</em>
        return part
      })}
    </span>
  )
}
