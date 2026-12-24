import { cloneElement, useContext, useEffect, useId, useRef, type ComponentType, type CSSProperties, type KeyboardEvent, type ReactElement, type ReactNode } from 'react'
import { BackIcon, Collapse, FolderLabels, FolderTabs, FoldToggle, Switch, folderFits, tabPanelId, usePhoneLayout, type IconProps } from '@kow/shared'
import './ModalForm.css'

/** The layout of a form in a centred dialog (Drawer variant="modal"): titled groups of fields, labels above the
    fields, two columns where the group is wide enough. Put `className="mform"` on the form. A FormRow with
    `stacked` fits in a group too. */

/** A titled group of fields. It is a `div`, not a `fieldset`: Safari leaves out the grid gap between a `fieldset`'s
    `legend` and its body, so the title ran into the text under it. `lead` is a short line under the title. With `fold`, the title is a button that
    shows and hides the group (for settings most people leave alone). `columns` is the grid on a wide dialog. */
export function FormGroup({ title, lead, error, fold, columns = 2, children }: {
  title: string
  lead?: ReactNode
  /** A refusal for the group as a whole. */
  error?: string
  fold?: { open: boolean; onToggle: () => void }
  columns?: 1 | 2 | 3
  children: ReactNode
}) {
  const titleId = useId()
  // Under a folder tab with the same name, the title is for screen readers only.
  const inTab = useContext(FolderLabels).includes(title)
  const body = (
    <div className="mform-body">
      {lead && <p className="mform-lead">{lead}</p>}
      <div className="mform-grid" style={{ '--mform-cols': columns } as CSSProperties}>{children}</div>
      {error && <span className="mform-error" role="alert">{error}</span>}
    </div>
  )
  if (!fold) {
    return (
      <div role="group" aria-labelledby={titleId} className="mform-group">
        <div id={titleId} className="mform-title" data-in-tab={inTab || undefined}>{title}</div>
        {body}
      </div>
    )
  }
  return (
    <div role="group" aria-label={title} className="mform-group" data-folded={fold.open ? undefined : ''}>
      <div className="mform-title">
        <FoldToggle open={fold.open} label={`${fold.open ? 'Hide' : 'Show'} ${title.toLowerCase()}`} onToggle={fold.onToggle}>{title}</FoldToggle>
      </div>
      <Collapse open={fold.open}><div className="mform-fold">{body}</div></Collapse>
    </div>
  )
}

/** The way back from a form that took the place of a list in the dialog (an account, opened from Accounts): a line of
    its own above the form's first group. */
export function FormBack({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return <button type="button" className="mform-back" onClick={onClick}><BackIcon />{children}</button>
}

/** One field: its label above, the control, then a hint and the refusal for it. The control gets the id, the
    hint as its description, and `aria-invalid` while it has an error. `wide` spans every column. */
export function Field({ label, hint, error, wide, children }: { label: string; hint?: ReactNode; error?: string; wide?: boolean; children: ReactElement<Record<string, unknown>> }) {
  const id = useId()
  const described = [hint && `${id}-hint`, error && `${id}-error`].filter(Boolean).join(' ') || undefined
  return (
    <div className={wide ? 'mform-field mform-wide' : 'mform-field'}>
      <label htmlFor={id}>{label}</label>
      {cloneElement(children, { id, 'aria-describedby': described, 'aria-invalid': error ? true : undefined })}
      {hint && <span id={`${id}-hint`} className="mform-hint">{hint}</span>}
      {error && <span id={`${id}-error`} className="mform-error" role="alert">{error}</span>}
    </div>
  )
}

/** On/off settings as one inset list: each row is its label (and hint) with the switch at the right. Spans every column. */
export function ToggleList({ children }: { children: ReactNode }) {
  return <div className="mform-toggles mform-wide">{children}</div>
}

export function ToggleRow({ label, hint, checked, disabled, onChange }: { label: string; hint?: string; checked: boolean; disabled?: boolean; onChange: (checked: boolean) => void }) {
  return <div className="mform-toggle"><Switch label={label} hint={hint} checked={checked} disabled={disabled} onChange={onChange} /></div>
}

/** Values that cannot change here, as one inset list like ToggleList: each row is its name and the value. Spans
    every column. */
export function FactList({ label, children }: { label: string; children: ReactNode }) {
  return <dl className="mform-facts mform-wide" aria-label={label}>{children}</dl>
}

/** `path`: the value is a file path, set in the monospace font, that wraps only after a slash. */
export function FactRow({ term, path, children }: { term: string; path?: boolean; children: ReactNode }) {
  return (
    <div className="mform-fact">
      <dt>{term}</dt>
      <dd data-path={path || undefined}>{path && typeof children === 'string' ? breakAfterSlashes(children) : children}</dd>
    </div>
  )
}

function breakAfterSlashes(path: string): ReactNode[] {
  return path.split(/(?<=\/)/).flatMap((part, i) => (i ? [<wbr key={i} />, part] : [part]))
}

/** A short status line: a test result, a pause, a refusal with no field. In a dialog footer it takes a whole row
    above the buttons. A negative notice is an alert; the others are status. */
export function FormNotice({ tone, children }: { tone: 'positive' | 'negative' | 'warning'; children: ReactNode }) {
  return <div className="mform-notice" data-tone={tone} role={tone === 'negative' ? 'alert' : 'status'}>{children}</div>
}

/** One section of a FormSections dialog. `invalid` marks its tab while a field in it has an error. `icon` goes before
    the title in the tab, and `count` (how many items the section holds) at its end, unless the error mark is there. */
export interface FormSection { id: string; title: string; icon?: ComponentType<IconProps>; count?: number; invalid?: boolean; content: ReactNode }

/** A long dialog form split into sections, like the settings of an app: a list of the sections at the left picks the one section the
    body shows. On a phone the sections are the tabs of a folder (`FolderTabs`), as on a settings page, or a row of tabs that
    scrolls when they do not fit one (`folderFits`). The body keeps the height of the tallest section, so
    the dialog does not jump. The caller holds the current section, so it can open the section of an error.
    `aside` goes above the list of sections, `head` above the body; on a phone they are, in turn, above the tabs. */
export function FormSections({ label, sections, value, onChange, aside, head }: {
  label: string
  sections: FormSection[]
  value: string
  onChange: (id: string) => void
  aside?: ReactNode
  head?: ReactNode
}) {
  const frame = useRef<HTMLDivElement>(null)
  const tabs = sections.map(({ id, title, icon, invalid }) => ({ id, label: title, icon, invalid }))
  const folder = usePhoneLayout() && folderFits(tabs)
  // A section can go away (Connection, for an engine with no connection); then the first one shows.
  const current = sections.some((s) => s.id === value) ? value : sections[0]?.id

  // On a phone the tabs are a row that scrolls sideways: keep the chosen one in view, also when the caller chooses it
  // (the section of an error, or of an address). The row has no size until its dialog has opened, so it is asked again
  // when it gets one.
  useEffect(() => {
    const tab = current ? document.getElementById(`${current}-tab`) : null
    const nav = tab?.parentElement
    if (!tab || !nav) return
    const show = () => {
      if (nav.scrollWidth <= nav.clientWidth) return
      const t = tab.getBoundingClientRect()
      const n = nav.getBoundingClientRect()
      if (t.left < n.left) nav.scrollLeft -= n.left - t.left
      else if (t.right > n.right) nav.scrollLeft += t.right - n.right
    }
    show()
    if (typeof ResizeObserver === 'undefined') return
    const sized = new ResizeObserver(show)
    sized.observe(nav)
    return () => sized.disconnect()
  }, [current, folder])

  // Focus goes to the tab, so it never stays in a section that is now hidden.
  const choose = (id: string) => {
    onChange(id)
    const body = frame.current?.closest('.drawer-body')
    if (body) body.scrollTop = 0
    document.getElementById(`${id}-tab`)?.focus()
  }
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const at = sections.findIndex((s) => s.id === current)
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key]
    const next = step ? (at + step + sections.length) % sections.length : event.key === 'Home' ? 0 : event.key === 'End' ? sections.length - 1 : -1
    if (next < 0) return
    event.preventDefault()
    choose(sections[next]!.id)
  }

  const panels = sections.map((section) => {
    const selected = section.id === current
    return (
      <div key={section.id} role="tabpanel" id={folder ? tabPanelId(section.id) : section.id} aria-labelledby={folder ? `tab-${section.id}` : `${section.id}-tab`}
        className="mform-panel" aria-hidden={selected ? undefined : true} inert={!selected}>
        {section.content}
      </div>
    )
  })

  // The sections have one place in the tree at every width, so a turn of the phone keeps what they hold (FolderTabs, `off`).
  return (
    <div ref={frame} className={folder ? 'mform-frame mform-folder' : 'mform-frame'}>
      <div className="mform-layout">
        <div className="mform-side">
          {aside && <div className="mform-aside">{aside}</div>}
          {!folder && <div className="mform-nav" role="tablist" aria-label={label} aria-orientation="vertical">
            {sections.map((section) => {
              const selected = section.id === current
              return (
                <button key={section.id} type="button" role="tab" id={`${section.id}-tab`} aria-controls={section.id} aria-selected={selected}
                  tabIndex={selected ? 0 : -1} data-invalid={section.invalid || undefined}
                  aria-label={section.invalid ? `${section.title}, has an error` : undefined} onClick={() => choose(section.id)} onKeyDown={onKeyDown}>
                  {section.icon && <span className="mform-nav-icon" aria-hidden="true"><section.icon /></span>}
                  <span className="mform-nav-title">{section.title}</span>
                  {section.count !== undefined && !section.invalid && <span className="mform-nav-count" aria-hidden="true">{section.count}</span>}
                </button>
              )
            })}
          </div>}
        </div>
        <div className="mform-main">
          {head && <div className="mform-head">{head}</div>}
          <FolderTabs label={label} tabs={tabs} value={current ?? ''} onChange={choose} off={!folder}>
            <div className="mform-panels">{panels}</div>
          </FolderTabs>
        </div>
      </div>
    </div>
  )
}
