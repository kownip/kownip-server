import { useToast } from '@kow/shared'
import { downloaderInput, type Downloader } from '../../../api/queries/downloader'
import { Field, FormGroup, ToggleList, ToggleRow } from '../../../components/ModalForm'
import { useClientWrites } from '../../../components/clientWrites'
import { CLIENTS_PATH } from '../../../components/navItems'
import { useNavigate } from '../../../router'
import { MIN_LIMIT_MB } from '../downloaderModel'
import { hasControls } from '../flavours'
import { SaveFooter } from './SectionFooter'
import { generalOf, generalPart, generalProblems } from './settingsModel'
import { useSettingsForm } from './useSettingsForm'

/** The name, whether kownip sends grabs here, and for a downloader in download mode how fast it may download. Delete
    is at the left of the footer. */
export function GeneralSection({ client }: { client: Downloader }) {
  const toast = useToast()
  const navigate = useNavigate()
  const f = useSettingsForm({
    client,
    saved: generalOf(client),
    problems: generalProblems,
    part: generalPart(client),
    fields: { speed_limit_bytes_per_second: 'mb' },
  })
  const deletion = useClientWrites({
    client,
    what: 'downloader',
    onSaved: (message) => { toast(message); navigate(CLIENTS_PATH) },
    onRefused: (refusal) => toast(refusal.text),
  })
  const del = (
    <button className="btn danger drawer-foot-start" type="button" disabled={deletion.checking || f.saving} onClick={() => deletion.remove(downloaderInput(client))}>
      {deletion.checking ? 'Checking…' : 'Delete'}
    </button>
  )
  return (
    <>
      <form id={f.formId} className="mform" onSubmit={f.submit} noValidate aria-label="General Settings">
        <FormGroup title="Downloader">
          <div className="mform-wide">
            <Field label="Name" error={f.errorOf('name')}>
              <input value={f.form.name} maxLength={100} autoComplete="off" onChange={(e) => f.set({ name: e.target.value })} />
            </Field>
          </div>
          <ToggleList>
            <ToggleRow label="Enabled" hint="kownip sends grabs only to an enabled downloader." checked={f.form.enabled} onChange={(enabled) => f.set({ enabled })} />
          </ToggleList>
        </FormGroup>
        {hasControls(client) && (
          <FormGroup title="Speed" lead="Limit how fast this downloader downloads. Playback and health checks are never limited.">
            <ToggleList>
              <ToggleRow label="Limit the Download Speed" checked={f.form.limited} onChange={(limited) => f.set({ limited })} />
            </ToggleList>
            <Field label="Speed Limit" hint={`In MB/s. Use ${MIN_LIMIT_MB} or more.`} error={f.errorOf('mb')}>
              <input type="number" inputMode="decimal" min={MIN_LIMIT_MB} step={0.1} value={f.form.limited ? f.form.mb : ''} disabled={!f.form.limited}
                placeholder="No Limit" onChange={(e) => f.set({ mb: e.target.value })} />
            </Field>
          </FormGroup>
        )}
      </form>
      <SaveFooter formId={f.formId} dirty={f.dirty} saving={f.saving} refusal={f.refusal} onCancel={f.cancel} start={del} />
      {f.dialog}
      {deletion.dialog}
    </>
  )
}
