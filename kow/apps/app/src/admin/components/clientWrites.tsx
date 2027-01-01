import { useState, type ReactNode } from 'react'
import { ApiError } from '@kow/shared'
import { useCheckClientDependents, useDeleteClient, useSaveClient, type ClientDependents, type DependentsChoice, type DownloadClient, type DownloadClientInput, type DownloadClientTestResult } from '../api/queries/downloadClients'
import { ClientDependentsDialog, dependentsOf, type DependentsAction } from './ClientDependentsDialog'
import { FormNotice } from './ModalForm'

/** A refusal from kownip for a client form: the text, and the field it is about when it names one. */
export interface Refusal { field?: string; text: string }

/** What a test says about a folder the client reports. A built-in engine runs inside kownip, so a path mapping never
    applies to it; another program's folder is mapped in the Path mappings section of its own dialog. */
export function folderNote(readable: boolean, builtin: boolean): string {
  if (readable) return 'kownip can read it'
  return builtin ? 'kownip cannot open its own download folder; check the disk and folder permissions' : 'kownip cannot read it; map the folder in Path Mappings'
}

/** The text of a 409 `client_in_use`: which indexers and how many open requests send their downloads here. */
export function inUseText(details: unknown): string {
  const { indexers = [], requests = [] } = (details ?? {}) as { indexers?: { name: string }[]; requests?: string[] }
  const parts = [
    ...(indexers.length > 0 ? [`the ${indexers.length === 1 ? 'indexer' : 'indexers'} ${indexers.map((i) => i.name).join(', ')}`] : []),
    ...(requests.length > 0 ? [`${requests.length} open ${requests.length === 1 ? 'request' : 'requests'}`] : []),
  ]
  return `${parts.join(' and ')} ${parts.length === 1 && indexers.length + requests.length === 1 ? 'sends its' : 'send their'} downloads to this client. Set them to another client first.`
}

export function refusalFor(error: unknown, what = 'download client'): Refusal {
  if (error instanceof ApiError) {
    if (error.code === 'client_in_use') {
      const text = inUseText(error.details)
      return { text: text.charAt(0).toUpperCase() + text.slice(1) }
    }
    const field = (error.details as { field?: string } | undefined)?.field
    return { field, text: error.message }
  }
  return { text: `Could not save the ${what}.` }
}

/** The line a test of a client leaves in a dialog's footer: it connected, or why not, and the folders it reads. */
export function TestNotice({ result, builtin }: { result: DownloadClientTestResult; builtin: boolean }) {
  const dirs = result.ok ? result.output_dirs ?? [] : []
  return (
    <FormNotice tone={!result.ok ? 'negative' : dirs.some((d) => !d.readable) ? 'warning' : 'positive'}>
      <span>{result.ok ? `Connected. Version ${result.version}.` : `The test failed: ${result.error?.message ?? 'no answer'}`}</span>
      {dirs.length > 0 && (
        <ul>
          {dirs.map((dir) => (
            <li key={dir.remote}>
              {dir.remote === dir.local ? dir.local : `${dir.remote} → ${dir.local}`}: {folderNote(dir.readable, builtin)}
            </li>
          ))}
        </ul>
      )}
    </FormNotice>
  )
}

/** The save and the delete of one client, with the question kownip asks first when the change leaves library files
    without a source (for Usenet files: no Usenet provider is left). moss decides that. A save is sent as it is, and a
    409 asks. A delete always confirms, so its counts come from the dependents check, or from a 409 when they changed in
    between. `dialog` is that question, to render once; `onRefused` hears every other refusal. */
export function useClientWrites({ client, onSaved, onRefused, what }: {
  /** The client being edited; none for a new one. */
  client?: DownloadClient
  onSaved: (message: string) => void
  onRefused: (refusal: Refusal) => void
  /** What the client is called in a message. */
  what?: string
}) {
  const save = useSaveClient()
  const remove = useDeleteClient()
  const check = useCheckClientDependents()
  const [asking, setAsking] = useState<{ action: DependentsAction; counts: ClientDependents; input: DownloadClientInput }>()

  const again = (choice?: DependentsChoice) => (choice === 'redownload' ? ' kownip removes its files and searches for them again.' : '')
  /** A refused delete or save: a 409 `client_has_dependents` asks about the files; anything else is a refusal. */
  const refused = (action: DependentsAction, input: DownloadClientInput) => (e: unknown) => {
    const counts = dependentsOf(e)
    if (counts) return setAsking({ action, counts, input })
    setAsking(undefined)
    onRefused(refusalFor(e, what))
  }

  const runSave = (input: DownloadClientInput, dependents?: DependentsChoice) => save.mutate(
    { client: input, existing: client?.id, dependents },
    { onSuccess: (saved) => onSaved(client ? `Saved ${saved.name}.${again(dependents)}` : `Added ${saved.name}.`), onError: refused('save', input) },
  )
  const runDelete = (input: DownloadClientInput, dependents?: DependentsChoice) => {
    if (!client) return
    remove.mutate({ client: client.id, dependents }, { onSuccess: () => onSaved(`Deleted ${client.name}.${again(dependents)}`), onError: refused('delete', input) })
  }

  /** Asks what would lose its source, then confirms. */
  const confirmDelete = (input: DownloadClientInput) => {
    if (!client) return
    check.mutate(client.id, {
      onSuccess: (counts) => setAsking({ action: 'delete', counts, input }),
      onError: (e) => onRefused(refusalFor(e, what)),
    })
  }

  const dialog: ReactNode = asking && client && (
    <ClientDependentsDialog
      action={asking.action}
      name={client.name}
      protocol={client.protocol}
      counts={asking.counts}
      pending={asking.action === 'delete' ? remove.isPending : save.isPending}
      onChoose={(choice) => (asking.action === 'delete' ? runDelete(asking.input, choice) : runSave(asking.input, choice))}
      onCancel={() => setAsking(undefined)}
    />
  )

  return {
    save: (input: DownloadClientInput) => runSave(input),
    remove: confirmDelete,
    saving: save.isPending,
    /** A delete asks what depends on the client. */
    checking: check.isPending,
    dialog,
  }
}
