// `#/device` and `#/device/:code`: the page that a device with no keyboard names on its screen, and in its QR code. moss
// builds both addresses (`verification_url` of startDeviceSignIn), so a change here changes them there.
import { useParams } from 'react-router'
import { ACCOUNT_ITEMS } from '@kow/shared'
import { Frame } from '../search/SearchPages'
import { DeviceSignIn } from './DeviceSignIn'
import './Preferences.css'

export function DevicePage() {
  const { code } = useParams()
  return <Frame title={ACCOUNT_ITEMS.device.label}><DeviceSignIn key={code} title="Code From Your Device" linkedCode={code} /></Frame>
}
