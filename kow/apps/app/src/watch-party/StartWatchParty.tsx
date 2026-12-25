// "Create room": ask for an optional name, create the room, open it. The room starts with no title: the host's
// next Play sets it (useRoomPlay). It is created from the Watch Party drawer or dropdown and the Watch Party page only.
import { useState } from 'react'
import { AddIcon, ApiError } from '@kow/shared'
import { FieldRow } from './FieldRow'
import { useCreateWatchPartyRoom } from '../queries/watchParty'
import { useDraft } from './draft'
import { useWatchPartySession } from './session'

function problemText(err: unknown): string {
  const code = err instanceof ApiError ? err.code : ''
  if (code === 'user_in_room') return 'You are already in a room. Leave it first.'
  if (code === 'bad_name') return 'That name is not allowed. Use 1 to 40 characters.'
  return 'Could not start the room. Try again.'
}

/** A name field (optional) in place of the two buttons (BrowseActions), with Create room and Cancel. */
export function CreateRoomField({ onCancel }: { onCancel: () => void }) {
  const session = useWatchPartySession()
  const create = useCreateWatchPartyRoom()
  const [name, setName] = useDraft('create/name', '')
  const [problem, setProblem] = useState<string>()
  const start = () => {
    const trimmed = name.trim()
    create.mutate(trimmed ? { name: trimmed } : {}, {
      onSuccess: (room) => session.enter({ id: room.id }),
      onError: (err) => setProblem(problemText(err)),
    })
  }
  return (
    <FieldRow from="create" label="Room name (optional)" placeholder="Room name (optional)" maxLength={40} value={name}
      onChange={(v) => { setName(v); setProblem(undefined) }} canSubmit={!create.isPending} submitLabel="Create room" icon={<AddIcon />}
      onSubmit={start} onCancel={onCancel} problem={problem} />
  )
}
