import { Icon, type IconProps } from './Icon'

/** A TV on its foot: a device that signs in with a code. */
export function TvIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <rect x="3" y="4.5" width="14" height="9" rx="1.5" />
      <path d="M7.5 16.5h5" />
    </Icon>
  )
}
