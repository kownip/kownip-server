import './Settings.css'
import { useCallback, useEffect, useMemo, useRef, useState, type ComponentType, type ReactNode } from 'react'
import { CastIcon, ConfirmDialog, DownloadIcon, Drawer, NameTagIcon, ServerIcon, SlidersIcon, usePhoneLayout, type IconProps } from '@kow/shared'
import type { Downloader, UsenetAccountState } from '../../../api/queries/downloader'
import { FormSections, type FormSection } from '../../../components/ModalForm'
import '../../../components/AcquisitionForms.css'
import { SECTION_LABELS, flavourOf, kindBesideName, type SectionId } from '../flavours'
import { AccountsSection } from './AccountsSection'
import { DownloadsSection } from './DownloadsSection'
import { GeneralSection } from './GeneralSection'
import { RoutingSection } from './RoutingSection'
import { SectionContext } from './SectionFooter'
import { StreamingSection } from './StreamingSection'

const ICONS: Record<SectionId, ComponentType<IconProps>> = {
  general: SlidersIcon, accounts: ServerIcon, downloads: DownloadIcon, streaming: CastIcon, routing: NameTagIcon,
}

/** The settings of one downloader: a centred dialog with a rail of its own, with the sections its kind and mode have.
    A section saves by itself, and a section that holds changes is kept while another shows. `section` and `account`
    come from the address (see `useSettingsLink`); a section the downloader does not have opens General. */
export function DownloaderSettingsModal({ client, live, section, account, onSection, onAccount, onClose }: {
  client: Downloader
  live: readonly UsenetAccountState[]
  section: SectionId
  account: string | null
  onSection: (section: SectionId) => void
  onAccount: (id: string | null) => void
  onClose: () => void
}) {
  const phone = usePhoneLayout()
  const [footer, setFooter] = useState<HTMLElement | null>(null)
  const [dirty, setDirty] = useState<Partial<Record<SectionId, boolean>>>({})
  const [asking, setAsking] = useState(false)
  const ids = flavourOf(client).sections
  const shown = ids.includes(section) ? section : 'general'

  // The sections get this one function for good: a new one on each change of `dirty` would make each section report its
  // state again, and that changes `dirty`.
  const closing = useRef({ dirty, onClose })
  useEffect(() => { closing.current = { dirty, onClose } })
  const canClose = useCallback(() => {
    const held = Object.values(closing.current.dirty).some(Boolean)
    if (held) setAsking(true)
    return !held
  }, [])
  const requestClose = useCallback(() => { if (canClose()) closing.current.onClose() }, [canClose])
  const reportFor = useCallback((id: SectionId) => (isDirty: boolean) => setDirty((now) => (now[id] === isDirty ? now : { ...now, [id]: isDirty })), [])

  const content = (id: SectionId): ReactNode => {
    switch (id) {
      case 'general': return <GeneralSection client={client} />
      case 'accounts': return <AccountsSection client={client} live={live} account={account} onEdit={onAccount} />
      case 'downloads': return <DownloadsSection client={client} />
      case 'streaming': return <StreamingSection client={client} />
      case 'routing': return <RoutingSection client={client} />
    }
  }
  const sections: FormSection[] = ids.map((id) => ({
    id: panelId(id),
    title: SECTION_LABELS[id],
    icon: ICONS[id],
    count: id === 'accounts' ? client.accounts?.length : undefined,
    content: <SectionScope id={id} active={shown === id} footer={footer} reportFor={reportFor} close={requestClose}>{content(id)}</SectionScope>,
  }))

  return (
    <Drawer
      title={`${client.name} settings`}
      description={kindBesideName(client)}
      variant={phone ? 'bottom' : 'modal'}
      className="acq-form-modal dlr-settings"
      onClose={onClose}
      canClose={canClose}
      footer={<div ref={setFooter} className="dlr-set-footer" />}
    >
      <FormSections label="Sections" sections={sections} value={panelId(shown)} onChange={(id) => onSection(sectionOf(id))} />
      {asking && (
        <ConfirmDialog title="Discard your changes?" confirmLabel="Discard" tone="danger" onConfirm={onClose} onCancel={() => setAsking(false)}>
          Some settings were changed and are not saved. Closing drops them.
        </ConfirmDialog>
      )}
    </Drawer>
  )
}

/** The dialog's ids are the section's own with a prefix, so they stay apart from other ids on the page. */
const panelId = (id: SectionId) => `dlr-set-${id}`
const sectionOf = (id: string) => id.replace(/^dlr-set-/, '') as SectionId

function SectionScope({ id, active, footer, reportFor, close, children }: {
  id: SectionId
  active: boolean
  footer: HTMLElement | null
  reportFor: (id: SectionId) => (dirty: boolean) => void
  close: () => void
  children: ReactNode
}) {
  const setDirty = useMemo(() => reportFor(id), [reportFor, id])
  const value = useMemo(() => ({ active, footer, close, setDirty }), [active, footer, close, setDirty])
  return <SectionContext.Provider value={value}>{children}</SectionContext.Provider>
}
