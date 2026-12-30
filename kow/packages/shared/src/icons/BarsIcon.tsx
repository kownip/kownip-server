import { Icon, type IconProps } from './Icon'

/** Three bars: the phone's More tab. As wide and as tall as the house and the calendar beside it. Lines alone look light next to
    their closed shapes, so these are a little thicker than the set's 1.5. */
export function BarsIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path strokeWidth="2.1" d="M4.55 4.8h10.9M4.55 10h10.9M4.55 15.2h10.9" />
    </Icon>
  )
}
