import { ChoiceList } from '@kow/shared'
import type { Downloader } from '../../../api/queries/downloader'
import { Field, FormGroup } from '../../../components/ModalForm'
import { SaveFooter } from './SectionFooter'
import { ACTIVE_JOBS_CHOICES, VERIFY_CHOICES, seedingOf, seedingPart, seedingProblems, type ActiveJobs, type SeedingForm, type Verify } from './settingsModel'
import { useSettingsForm } from './useSettingsForm'

/** How a downloader in download mode treats a grab: a Usenet one works on a few at a time and checks their
    articles first, a torrent one seeds it. */
export function DownloadsSection({ client }: { client: Downloader }) {
  return client.kind === 'usenet' ? <VerifyForm client={client} /> : <SeedingForm client={client} />
}

function VerifyForm({ client }: { client: Downloader }) {
  const f = useSettingsForm({
    client,
    saved: { verify: client.verify ?? 'header', active_jobs: client.active_jobs ?? '2' },
    problems: () => ({}),
    part: (form) => form,
  })
  return (
    <>
      <form id={f.formId} className="mform" onSubmit={f.submit} noValidate aria-label="Downloads Settings">
        <FormGroup title="Article Check" lead="How much of a release kownip checks on your provider before it downloads it.">
          <div className="mform-wide">
            <ChoiceList label="Article Check" stacked value={f.form.verify} choices={VERIFY_CHOICES} onChange={(verify) => f.set({ verify: verify as Verify })} />
          </div>
        </FormGroup>
        <FormGroup title="Active Jobs" lead="How many grabs this downloader checks and downloads at the same time. The others wait for their turn, oldest first.">
          <Field label="Active Jobs" error={f.errorOf('active_jobs')}>
            <select value={f.form.active_jobs} onChange={(e) => f.set({ active_jobs: e.target.value as ActiveJobs })}>
              {ACTIVE_JOBS_CHOICES.map((c) => <option key={c.value} value={c.value}>{c.label}</option>)}
            </select>
          </Field>
        </FormGroup>
      </form>
      <SaveFooter formId={f.formId} dirty={f.dirty} saving={f.saving} refusal={f.refusal} onCancel={f.cancel} />
      {f.dialog}
    </>
  )
}

function SeedingForm({ client }: { client: Downloader }) {
  const f = useSettingsForm<SeedingForm>({
    client,
    saved: seedingOf(client),
    problems: seedingProblems,
    part: seedingPart,
    fields: { seed_ratio: 'seedRatio', seed_minutes: 'seedMinutes' },
  })
  return (
    <>
      <form id={f.formId} className="mform" onSubmit={f.submit} noValidate aria-label="Downloads Settings">
        <FormGroup title="Seeding" lead="When kownip stops sharing a finished download with other peers.">
          <Field label="Stop Seeding at Ratio" hint="Leave it empty to seed with no end." error={f.errorOf('seedRatio')}>
            <input type="number" min={0} max={1000} step="0.1" value={f.form.seedRatio} placeholder="Never" onChange={(e) => f.set({ seedRatio: e.target.value })} />
          </Field>
          <Field label="Stop Seeding After Minutes" hint="Leave it empty to seed with no end." error={f.errorOf('seedMinutes')}>
            <input type="number" min={0} value={f.form.seedMinutes} placeholder="Never" onChange={(e) => f.set({ seedMinutes: e.target.value })} />
          </Field>
        </FormGroup>
      </form>
      <SaveFooter formId={f.formId} dirty={f.dirty} saving={f.saving} refusal={f.refusal} onCancel={f.cancel} />
      {f.dialog}
    </>
  )
}
