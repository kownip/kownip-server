import { Icon, type IconProps } from './Icon'

/** Two straight lines of pictures, each a wide one and the next: the shelves view. Every shape is closed: an open one at the edge
 *  reads as an icon that is cut off. */
export function ViewShelvesIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <rect x="2.75" y="3.25" width="8" height="5" rx="1.25" />
      <rect x="13.75" y="3.25" width="3.5" height="5" rx="1.25" />
      <rect x="2.75" y="11.75" width="8" height="5" rx="1.25" />
      <rect x="13.75" y="11.75" width="3.5" height="5" rx="1.25" />
    </Icon>
  )
}
