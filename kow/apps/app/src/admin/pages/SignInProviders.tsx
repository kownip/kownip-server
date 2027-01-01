import { useState } from 'react'
import { AddIcon, ErrorPanel, SkeletonBar, unreachableText, useToast } from '@kow/shared'
import { useSignInProviders, type SignInProvider } from '../api/queries/signInProviders'
import { AddCard, SettingsCard } from '../components/SettingsCard'
import { FormNotice } from '../components/ModalForm'
import { SignInProviderModal } from '../components/SignInProviderModal'
import { Link } from '../router'
import { PUBLIC_URL_LINK, UNKNOWN_CHOICES, issuerHost, plural } from './signInProvidersModel'

/** What the dialog is open for: a new provider, or one provider (`added` just after its first save). */
type Open = { id?: string; added?: boolean } | null

/** The outside sign-in providers as cards, in button order, and the dialog that adds and edits them. `publicUrlSet`
    says whether KOWNIP_SERVER_PUBLIC_URL has a value: with none, a provider can be saved but not turned on. */
export function SignInProviders({ publicUrlSet }: { publicUrlSet: boolean }) {
  const toast = useToast()
  const providersQ = useSignInProviders()
  const [open, setOpen] = useState<Open>(null)
  const providers = providersQ.data ?? []
  const editing = open?.id ? providers.find((p) => p.id === open.id) : undefined

  if (providersQ.isPending) {
    return (
      <ul className="settings-cards" aria-label="Loading">
        <li className="settings-card"><SkeletonBar width={120} /><SkeletonBar width="80%" /></li>
      </ul>
    )
  }
  if (providersQ.isError && !providersQ.data) {
    return <ErrorPanel error={providersQ.error} title="Couldn't load the sign-in providers" onRetry={() => void providersQ.refetch()} />
  }

  return (
    <div className="set-stack">
      {!publicUrlSet && (
        <FormNotice tone="warning">
          Set the public URL first. A provider sends people back to this address after they sign in. <Link to={PUBLIC_URL_LINK}>Set the Public URL</Link>.
        </FormNotice>
      )}
      <ul className="settings-cards" aria-label="Sign-in Providers">
        {providers.map((provider) => <ProviderCard key={provider.id} provider={provider} onOpen={() => setOpen({ id: provider.id })} />)}
        <AddCard label="Add Provider" icon={<AddIcon />} onPress={() => setOpen({})} />
      </ul>
      {open && (open.id === undefined || editing) && (
        <SignInProviderModal
          key={open.id ?? 'new'}
          provider={editing}
          added={open.added}
          onClose={() => setOpen(null)}
          onSaved={(saved, created) => {
            if (created) setOpen({ id: saved.id, added: true })
            else { setOpen(null); toast(`Saved ${saved.label}.`) }
          }}
          onDeleted={(message) => { setOpen(null); toast(message) }}
        />
      )}
    </div>
  )
}

function ProviderCard({ provider, onOpen }: { provider: SignInProvider; onOpen: () => void }) {
  const failing = !!provider.status.error
  return (
    <SettingsCard
      name={provider.label}
      openLabel={`Edit ${provider.label}`}
      onOpen={onOpen}
      status={{
        dot: !provider.enabled ? 'muted' : failing ? 'warning' : 'active',
        segments: [provider.enabled ? 'On' : 'Off', issuerHost(provider.issuer)],
      }}
    >
      <span className="card-chips">
        <span className="card-chip"><span className="card-chip-text">New accounts: {UNKNOWN_CHOICES.find((c) => c.value === provider.unknown_users)?.label}</span></span>
        <span className="card-chip"><span className="card-chip-text">{plural(provider.link_count, 'linked account', 'linked accounts')}</span></span>
        {provider.pending_count > 0 && <span className="card-chip"><span className="card-chip-text">{provider.pending_count} waiting for approval</span></span>}
        {!provider.client_id && <span className="card-chip"><span className="card-chip-text">No client ID</span></span>}
      </span>
      {failing && <span className="settings-card-error">{unreachableText(provider.status.error)}</span>}
    </SettingsCard>
  )
}
