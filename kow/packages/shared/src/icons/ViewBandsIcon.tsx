import { Icon, type IconProps } from './Icon'

/** Four staggered tiles, where no line cuts through: the bands of Discover. */
export function ViewBandsIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <rect x="2.75" y="2.75" width="8.5" height="5" rx="1.25" />
      <rect x="14.25" y="2.75" width="3" height="8.5" rx="1.25" />
      <rect x="2.75" y="10.75" width="3" height="6.5" rx="1.25" />
      <rect x="8.75" y="14.25" width="8.5" height="3" rx="1.25" />
    </Icon>
  )
}
