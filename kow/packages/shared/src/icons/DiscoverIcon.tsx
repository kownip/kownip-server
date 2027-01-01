import { Icon, type IconProps } from './Icon'

/** A compass. */
export function DiscoverIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <circle cx="10" cy="10" r="7" />
      <path d="M12.9 7.1 11.4 11.4 7.1 12.9 8.6 8.6z" />
    </Icon>
  )
}
