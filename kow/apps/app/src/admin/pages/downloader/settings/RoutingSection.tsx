import type { Downloader } from '../../../api/queries/downloader'
import { Field, FormGroup, ToggleList, ToggleRow } from '../../../components/ModalForm'
import { TagsField } from '../../../components/TagsField'
import { SaveFooter } from './SectionFooter'
import { ROUTING_FIELDS, routingOf, routingPart, routingProblems, type OnImportFailure } from './settingsModel'
import { useSettingsForm } from './useSettingsForm'

/** How kownip labels and orders what it sends to this downloader, and what it does when a download ends. */
export function RoutingSection({ client }: { client: Downloader }) {
  const f = useSettingsForm({ client, saved: routingOf(client), problems: routingProblems, part: routingPart, fields: ROUTING_FIELDS })
  // Identifiers: no capitals, corrections or spell check added by the keyboard.
  const plain = { autoCapitalize: 'none', autoCorrect: 'off', spellCheck: false } as const
  return (
    <>
      <form id={f.formId} className="mform" onSubmit={f.submit} noValidate aria-label="Routing Settings">
        <FormGroup title="Routing" lead="How kownip labels and orders what it sends here.">
          <Field label="Category" error={f.errorOf('category')}>
            <input value={f.form.category} {...plain} onChange={(e) => f.set({ category: e.target.value })} />
          </Field>
          <Field label="Priority" hint="1 is first among clients of one protocol." error={f.errorOf('priority')}>
            <input type="number" min={1} max={50} value={f.form.priority} onChange={(e) => f.set({ priority: e.target.value })} />
          </Field>
          <TagsField label="Tags" hint="A title with the same tag sends its downloads to a client with it." value={f.form.tags} onChange={(tags) => f.set({ tags })} error={f.errorOf('tags')} />
        </FormGroup>
        <FormGroup title="When a Download Ends" lead="What kownip keeps after it is done with a download.">
          <ToggleList>
            <ToggleRow label="Remove Completed Downloads After Import" checked={f.form.removeCompleted} onChange={(removeCompleted) => f.set({ removeCompleted })} />
            <ToggleRow label="Remove Failed Downloads" checked={f.form.removeFailed} onChange={(removeFailed) => f.set({ removeFailed })} />
            <ToggleRow label="Search Again After a Failed Download" hint="Block the release and look for another one, also for downloads that no request asked for."
              checked={f.form.redownloadFailed} onChange={(redownloadFailed) => f.set({ redownloadFailed })} />
          </ToggleList>
          {f.errorOf('redownloadFailed') && <span className="mform-error mform-wide" role="alert">{f.errorOf('redownloadFailed')}</span>}
          <Field label="When an Import Fails" wide hint="Wait keeps the download until you retry the import or remove it. Search blocks this release and looks for another one." error={f.errorOf('onImportFailure')}>
            <select value={f.form.onImportFailure} onChange={(e) => f.set({ onImportFailure: e.target.value as OnImportFailure })}>
              <option value="wait">Wait for Me</option>
              <option value="research">Search for Another Release</option>
            </select>
          </Field>
        </FormGroup>
      </form>
      <SaveFooter formId={f.formId} dirty={f.dirty} saving={f.saving} refusal={f.refusal} onCancel={f.cancel} />
      {f.dialog}
    </>
  )
}
