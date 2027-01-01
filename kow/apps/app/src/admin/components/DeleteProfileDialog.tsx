import { useState } from 'react'
import { ConfirmDialog, Select } from '@kow/shared'
import { type ProfileUsage, useDeleteQualityProfile, useProfileUsage, useQualityProfiles } from '../api/queries/qualities'
import { refusalFor } from '../pages/acquisitionModel'

/** What uses the profile, as short phrases ("2 films", "the server default"). */
export function usesOf(usage: ProfileUsage): string[] {
  const count = (n: number, one: string, many: string) => (n > 0 ? [`${n} ${n === 1 ? one : many}`] : [])
  return [
    ...(usage.server_default ? ['the server default'] : []),
    ...count(usage.libraries, 'library default', 'library defaults'),
    ...count(usage.movies, 'movie', 'movies'),
    ...count(usage.series, 'series', 'series'),
    ...count(usage.requests, 'request', 'requests'),
  ]
}

/** Deletes a profile. While something uses it, the administrator picks the profile that takes over every use. */
export function DeleteProfileDialog({ profile, onDeleted, onCancel }: {
  profile: { id: string; name: string }
  onDeleted: (message: string) => void
  onCancel: () => void
}) {
  const usage = useProfileUsage(profile.id)
  const profiles = useQualityProfiles()
  const remove = useDeleteQualityProfile()
  const [replacement, setReplacement] = useState<string>()
  const [problem, setProblem] = useState<string>()
  const others = (profiles.data?.items ?? []).filter((p) => p.id !== profile.id)
  const uses = usage.data ? usesOf(usage.data) : []
  const inUse = uses.length > 0
  const chosen = others.find((p) => p.id === replacement)

  const confirm = () => {
    setProblem(undefined)
    remove.mutate(
      { id: profile.id, replacement: inUse ? replacement : undefined },
      {
        onSuccess: () => onDeleted(chosen ? `Deleted ${profile.name}. ${chosen.name} now takes its place.` : `Deleted ${profile.name}.`),
        onError: (error) => setProblem(refusalFor(error).text),
      },
    )
  }

  return (
    <ConfirmDialog
      tone="danger"
      title={`Delete ${profile.name}?`}
      confirmLabel="Delete"
      pendingLabel="Deleting…"
      pending={remove.isPending}
      confirmDisabled={usage.isPending || (inUse && !chosen)}
      onConfirm={confirm}
      onCancel={onCancel}
    >
      {usage.isPending ? (
        <p>Checking what uses {profile.name}…</p>
      ) : !inUse ? (
        <p>Nothing uses {profile.name}. This cannot be undone.</p>
      ) : others.length === 0 ? (
        <p>{profile.name} is used by {uses.join(', ')}. Add another profile first: it takes the place of {profile.name}.</p>
      ) : (
        <>
          <p>{profile.name} is used by {uses.join(', ')}. Pick the profile that takes its place. This cannot be undone.</p>
          <Select
            field
            name="Replacement Profile"
            value={chosen?.name ?? 'Pick a Profile'}
            items={others.map((p) => ({ label: p.name, checked: p.id === replacement, onSelect: () => setReplacement(p.id) }))}
          />
        </>
      )}
      {problem && <p role="alert">{problem}</p>}
    </ConfirmDialog>
  )
}
