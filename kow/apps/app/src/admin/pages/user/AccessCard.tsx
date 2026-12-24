import { useState, type FormEvent, type ReactNode } from 'react'
import { useToast } from '@kow/shared'
import { useUpdateUser, type User, type UserPatch } from '../../api/queries/users'
import { refusalFor, type Refusal } from '../usersModel'
import { SaveBar } from '../../components/SaveBar'
import { Card } from '../insights/InsightsParts'
import './AccessTab.css'

/** Sends one card's changed fields. `refusal` is the server's answer to the last save, until the next edit. */
export function useAccessSave(user: User) {
  const update = useUpdateUser()
  const toast = useToast()
  const [refusal, setRefusal] = useState<Refusal>()
  const save = (patch: UserPatch, saved: () => void, failed?: () => void) => {
    setRefusal(undefined)
    update.mutate({ id: user.id, patch }, {
      onSuccess: (next) => { saved(); toast(`Saved ${next.display_name}.`) },
      onError: (error) => { setRefusal(refusalFor(error)); failed?.() },
    })
  }
  return { save, pending: update.isPending, refusal, setRefusal, clear: () => setRefusal(undefined) }
}

/** A card that is its own form. Discard and Save sit under the content, and only while the draft differs, so the
    content above never moves. */
export function AccessCard({ title, about, dirty, pending, error, onSave, onDiscard, children }: {
  title: string
  about?: string
  dirty: boolean
  pending: boolean
  error?: string
  onSave: () => void
  onDiscard: () => void
  children: ReactNode
}) {
  const submit = (event: FormEvent) => { event.preventDefault(); onSave() }
  return (
    <Card title={title} about={about}>
      <form className="acc-form" onSubmit={submit} aria-label={title}>
        {children}
        <SaveBar dirty={dirty} pending={pending} error={error} onDiscard={onDiscard} />
      </form>
    </Card>
  )
}
