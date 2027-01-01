import { ChoiceList } from '@kow/shared'
import type { Downloader } from '../../../api/queries/downloader'
import { Field, FormGroup, ToggleList, ToggleRow } from '../../../components/ModalForm'
import { accountRoles } from '../downloaderModel'
import { SaveFooter } from './SectionFooter'
import { UNHEALTHY_CHOICES, VERIFY_CHOICES, streamingOf, streamingPart, streamingProblems, type OnUnhealthy, type Verify } from './settingsModel'
import { useSettingsForm } from './useSettingsForm'

/** How an on-demand downloader streams: the check before a release is added, what happens to a file that goes bad,
    and the connections each account keeps open. */
export function StreamingSection({ client }: { client: Downloader }) {
  const f = useSettingsForm({ client, saved: streamingOf(client), problems: streamingProblems(client), part: streamingPart(client) })
  const { form } = f
  const accounts = accountRoles(client.accounts ?? [])

  return (
    <>
      <form id={f.formId} className="mform" onSubmit={f.submit} noValidate aria-label="Streaming Settings">
        <FormGroup title="Article Check" lead="How much of a release kownip checks on your provider before it adds the files to the library.">
          <div className="mform-wide">
            <ChoiceList label="Article Check" stacked value={form.verify} choices={VERIFY_CHOICES} onChange={(verify) => f.set({ verify: verify as Verify })} />
          </div>
        </FormGroup>
        <FormGroup title="Repair" lead="A file can lose articles after it is added. The health check finds it, and kownip tries to fix the file first.">
          <ToggleList>
            <ToggleRow label="Repair With PAR2" hint="kownip repairs the file from the release's PAR2 files, one file at a time."
              checked={form.repair} onChange={(repair) => f.set({ repair })} />
          </ToggleList>
        </FormGroup>
        <FormGroup title="When a File Goes Bad" lead="What kownip does when a file misses articles at two health checks in a row, and repair is off or fails.">
          <div className="mform-wide">
            <ChoiceList label="When a File Goes Bad" stacked value={form.on_unhealthy} choices={UNHEALTHY_CHOICES}
              onChange={(on_unhealthy) => f.set({ on_unhealthy: on_unhealthy as OnUnhealthy })} />
          </div>
        </FormGroup>
        <FormGroup title="Connections Kept Open" lead="Kept open on each account while nothing plays, so a stream starts at once. Empty keeps 2, or fewer to fit.">
          {accounts.map(({ account, role }) => (
            <Field key={account.id} label={account.name} hint={`${role} · ${account.connections} connections`}>
              <input type="number" min={0} max={account.connections} value={form.idle[account.id] ?? ''} placeholder={String(Math.min(2, account.connections))}
                onChange={(e) => f.set({ idle: { ...form.idle, [account.id]: e.target.value } })} />
            </Field>
          ))}
          {f.errorOf('idle') && <span className="mform-error mform-wide" role="alert">{f.errorOf('idle')}</span>}
        </FormGroup>
      </form>
      <SaveFooter formId={f.formId} dirty={f.dirty} saving={f.saving} refusal={f.refusal} onCancel={f.cancel} />
      {f.dialog}
    </>
  )
}
