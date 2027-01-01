// `#/about`: which versions run here, the licences and the project. A phone opens it from More.
import { ACCOUNT_ITEMS, SettingGroup, SettingLinkRow, SettingRow, useServerInfo } from '@kow/shared'
import { Frame } from '../search/SearchPages'

const PROJECT = 'https://github.com/kownip/kownip-server'

export function AboutPage() {
  const server = useServerInfo()
  const info = server.data
  const unknown = server.isPending ? '' : 'Not available'
  const data = info?.attributions ?? []
  return (
    <Frame title={ACCOUNT_ITEMS.about.label}>
      <div>
        <SettingGroup title="Versions">
          {info?.name && <SettingRow label="Server Name">{info.name}</SettingRow>}
          <SettingRow label="Server">{info?.version ?? unknown}</SettingRow>
          <SettingRow label="Server API">{info?.spec_version ?? unknown}</SettingRow>
          <SettingRow label="Web App">{__APP_VERSION__}</SettingRow>
        </SettingGroup>
        <SettingGroup title="Licences" footer="kownip is free software under the GNU Affero General Public License, version 3.">
          <SettingLinkRow label="Licence of kownip" href={`${PROJECT}/blob/main/LICENSE`} />
          <SettingLinkRow label="Licences of Included Software" href={`${PROJECT}/tree/main/LICENSES`} />
          {data.map((line) => <SettingRow key={line} label={line} />)}
        </SettingGroup>
        <SettingGroup title="Project">
          <SettingLinkRow label="kownip on GitHub" href={PROJECT} />
        </SettingGroup>
      </div>
    </Frame>
  )
}
