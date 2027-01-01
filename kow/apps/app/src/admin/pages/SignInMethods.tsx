import { useState } from 'react'
import { passkeysOn, passwordsOn, SettingsGroup, SettingsRow, Switch, useServerInfo } from '@kow/shared'
import type { ServerSetting } from '../api/queries/settings'
import { SECURITY_APPS } from '../components/navItems'
import { Link } from '../router'
import { PUBLIC_URL_LINK } from './signInProvidersModel'

type Method = 'passkey' | 'password'

/** The value of the sign-in methods setting for a pair of switches. moss has no value for "neither". */
const valueOf = (passkeys: boolean, passwords: boolean) => (passkeys && passwords ? 'both' : passkeys ? 'passkey' : 'password')

/** The two ways to sign in, one switch each, and whether kownip can sign people in to other apps. Both switches write the
    one setting (`KOWNIP_ACCOUNTS_SIGNIN_METHODS`). A pill shows only when moss reports something else than the switch
    says: passkeys need a public URL with a host name, and passwords stay on while passkeys cannot work. */
export function SignInMethods({ setting, saving, saved, error, onSave }: {
  /** Undefined while the server does not list it: the switches are then off limits. */
  setting: ServerSetting | undefined
  saving: boolean
  saved: boolean
  error?: string
  onSave: (key: string, value: string) => void
}) {
  const info = useServerInfo()
  // The switch used last: the stamp and a refusal show on its row.
  const [used, setUsed] = useState<Method>('passkey')
  const value = setting ? String(setting.value ?? 'both') : undefined
  const passkeysWork = passkeysOn(info.data)
  const passwordsWork = passwordsOn(info.data)
  const passkeys = value ? value !== 'password' : passkeysWork === true
  const passwords = value ? value !== 'passkey' : passwordsWork === true
  const locked = !setting?.writable || saving
  // Without a working passkey sign-in, passwords are the only way in.
  const passwordsNeeded = passwords && (!passkeys || passkeysWork === false)

  const choose = (method: Method, on: boolean) => {
    if (!setting) return
    setUsed(method)
    onSave(setting.key, method === 'passkey' ? valueOf(on, passwords) : valueOf(passkeys, on))
  }
  const feedback = (method: Method) => ({ saved: saved && used === method, error: used === method ? error : undefined })
  const publicUrl = <Link to={PUBLIC_URL_LINK}>public URL</Link>

  return (
    <SettingsGroup label="Sign-in Methods">
      <SettingsRow
        id={setting?.key}
        name="Passkeys"
        badge={!saving && passkeys && passkeysWork === false && <span className="pill warning">Needs a Public URL</span>}
        desc={passkeys && passkeysWork === false
          ? <>Passkeys work when the {publicUrl} has a host name and uses https, or is localhost. An IP address cannot have passkeys.</>
          : !passkeys
            ? 'Nobody can sign in with a passkey or add one. Saved passkeys are kept.'
            : !passwords
              ? 'People sign in with a passkey. To turn passkeys off, turn passwords on first.'
              : 'People can add passkeys in Preferences and sign in with them.'}
        {...feedback('passkey')}
      >
        <Switch label="Passkeys" text={passkeys ? 'On' : 'Off'} checked={passkeys} disabled={locked || (passkeys && !passwords)} onChange={(on) => choose('passkey', on)} />
      </SettingsRow>
      <SettingsRow
        name="Passwords"
        badge={!saving && !passwords && passwordsWork && <span className="pill warning">Still on</span>}
        desc={!passwords
          ? passwordsWork
            ? 'Passwords stay on until passkeys work.'
            : 'People sign in with a passkey or a sign-in link.'
          : passwordsNeeded
            ? 'People sign in with a username and password. To turn passwords off, passkeys must be on and work.'
            : 'People can sign in with a username and password. To turn this off, add a passkey to your own account first.'}
        {...feedback('password')}
      >
        <Switch label="Passwords" text={passwords ? 'On' : 'Off'} checked={passwords} disabled={locked || passwordsNeeded} onChange={(on) => choose('password', on)} />
      </SettingsRow>
      <SettingsRow
        name="Sign in to Other Apps"
        badge={info.data && <span className={`pill ${info.data.oidc_provider ? 'positive' : 'neutral'}`}>{info.data.oidc_provider ? 'On' : 'Off'}</span>}
        desc={info.data && (info.data.oidc_provider
          ? <>Other apps can sign people in through kownip. Add them on the <Link to={SECURITY_APPS}>Apps</Link> tab.</>
          : <>To turn on: set a {publicUrl} that uses https, or is localhost.</>)}
      />
    </SettingsGroup>
  )
}
