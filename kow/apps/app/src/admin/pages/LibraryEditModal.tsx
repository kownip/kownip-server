import { useId, useState, type FormEvent } from 'react'
import { type Library, useUpdateLibrary } from '../api/queries/libraries'
import { mutationMessage } from '../api/jobActions'
import { Drawer, DrawerCancel, FolderIcon, WatchPartyIcon, MetadataIcon, SlidersIcon, usePhoneLayout, useChanged } from '@kow/shared'
import { ScheduleInput } from '../components/ScheduleInput'
import { FactList, FactRow, Field, FormGroup, FormNotice, FormSections, ToggleList, ToggleRow, type FormSection } from '../components/ModalForm'
import { KIND_LABEL, scheduleOf } from './librariesModel'
import './LibraryEditModal.css'

interface LibraryEditModalProps {
  library: Library
  onClose: () => void
}

/** Edit a library in a centred dialog (a bottom drawer on a phone), its settings split into sections (General, Folders, Metadata,
    Sharing) with a list of them at the left (folder tabs on a phone). Only what can be changed is a control; the kind and root path are read-only because moss
    fixes them at creation. Save closes the dialog (the save hook shows a toast). Removing a library is a row-menu
    action, never an edit. */
export function LibraryEditModal({ library, onClose }: LibraryEditModalProps) {
  const phone = usePhoneLayout()
  const update = useUpdateLibrary()
  const formId = useId()
  const generalId = `${formId}-general`
  const foldersId = `${formId}-folders`
  const metadataId = `${formId}-metadata`
  const sharingId = `${formId}-sharing`
  const [section, setSection] = useState(generalId)
  const [name, setName] = useState(library.name)
  const [scanSchedule, setScanSchedule] = useState(scheduleOf(library))
  const [scheduleOk, setScheduleOk] = useState(true)
  const [autoMetadata, setAutoMetadata] = useState(library.auto_metadata)
  const [watchPartySharing, setWatchPartySharing] = useState(library.watch_party_sharing ?? false)
  const changed = useChanged([name, scanSchedule, autoMetadata, watchPartySharing])
  const [nameError, setNameError] = useState<string>()
  const [formError, setFormError] = useState<string>()

  const editError = update.isError ? mutationMessage(update.error, 'update') : undefined
  const error = formError ?? editError

  const clearErrors = () => {
    setNameError(undefined)
    setFormError(undefined)
    if (update.isError) update.reset()
  }

  const refuseName = (text: string) => {
    setNameError(text)
    setSection(generalId)
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const trimmed = name.trim()
    if (!trimmed) return refuseName('Give the library a name.')
    if (trimmed.length > 200) return refuseName('Keep the name under 200 characters.')
    if (!scheduleOk) {
      setSection(generalId)
      return setFormError('Fix the scan schedule first.')
    }
    clearErrors()
    update.mutate(
      {
        id: library.id,
        // The sharing setting goes only when it changed, so saving a rename never touches it.
        patch: { name: trimmed, scan_schedule: scanSchedule, auto_metadata: autoMetadata, ...(watchPartySharing !== (library.watch_party_sharing ?? false) ? { watch_party_sharing: watchPartySharing } : {}) },
      },
      { onSuccess: onClose },
    )
  }

  const sections: FormSection[] = [
    {
      id: generalId,
      title: 'General',
      icon: SlidersIcon,
      invalid: !!nameError || !scheduleOk,
      content: (
        <FormGroup title="General" lead="The library's name and when kownip scans it for new files." columns={1}>
          <Field label="Name" error={nameError}>
            <input
              value={name}
              onChange={(e) => { setName(e.target.value); clearErrors() }}
              maxLength={200}
              autoComplete="off"
              data-autofocus=""
            />
          </Field>
          <div className="mform-field">
            <span className="mform-label">Scan schedule</span>
            <ScheduleInput
              label="Scan schedule"
              allowManual
              value={scanSchedule}
              onChange={(text, valid) => { setScanSchedule(text); setScheduleOk(valid); clearErrors() }}
            />
          </div>
        </FormGroup>
      ),
    },
    {
      id: foldersId,
      title: 'Folders',
      icon: FolderIcon,
      count: 1,
      content: (
        <FormGroup
          title="Folders"
          lead="kownip fixes the kind and root folder at creation. To change them, remove the library and add it again."
          columns={1}
        >
          <FactList label="Fixed at creation">
            <FactRow term="Kind">{KIND_LABEL[library.kind]}</FactRow>
            <FactRow term="Root folder" path>{library.root_path}</FactRow>
          </FactList>
        </FormGroup>
      ),
    },
    {
      id: metadataId,
      title: 'Metadata',
      icon: MetadataIcon,
      content: (
        <FormGroup title="Metadata" lead="How titles in this library are matched and described." columns={1}>
          <ToggleList>
            <ToggleRow
              label="Automatically look up metadata"
              hint="After a scan, kownip matches new files to titles and fetches their details and artwork."
              checked={autoMetadata}
              onChange={(on) => { setAutoMetadata(on); clearErrors() }}
            />
          </ToggleList>
        </FormGroup>
      ),
    },
    {
      id: sharingId,
      title: 'Sharing',
      icon: WatchPartyIcon,
      content: (
        <FormGroup title="Sharing" lead="Who else can watch titles from this library." columns={1}>
          <ToggleList>
            <ToggleRow
              label="Allow sharing in Watch Party"
              hint="A host can share titles from this library with people who cannot open it."
              checked={watchPartySharing}
              onChange={(on) => { setWatchPartySharing(on); clearErrors() }}
            />
          </ToggleList>
        </FormGroup>
      ),
    },
  ]

  const footer = (
    <>
      {error && <FormNotice tone="negative">{error}</FormNotice>}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={update.isPending}>{update.isPending ? 'Saving…' : 'Save changes'}</button>
    </>
  )

  return (
    <Drawer
      title="Edit library"
      description={<>Configure how “{library.name}” is scanned and matched.</>}
      onClose={onClose}
      unsaved={changed && !update.isPending}
      variant={phone ? 'bottom' : 'modal'}
      className="library-edit-modal"
      footer={footer}
    >
      <form id={formId} className="mform" onSubmit={submit} aria-label={`Edit ${library.name}`}>
        <FormSections label="Library settings" sections={sections} value={section} onChange={setSection} />
      </form>
    </Drawer>
  )
}
