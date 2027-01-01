import { Icon, type IconProps } from './Icon'

/** Two lines of pictures that go on past the edge: the shelves view. */
export function ViewShelvesIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <rect x="2.75" y="3.25" width="8" height="5" rx="1.25" />
      <path d="M17.25 3.25h-2a1.25 1.25 0 0 0-1.25 1.25V7a1.25 1.25 0 0 0 1.25 1.25h2" />
      <rect x="2.75" y="11.75" width="8" height="5" rx="1.25" />
      <path d="M17.25 11.75h-2A1.25 1.25 0 0 0 14 13v2.5a1.25 1.25 0 0 0 1.25 1.25h2" />
    </Icon>
  )
}
