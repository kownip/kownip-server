import { Icon, type IconProps } from './Icon'
import './WatchedIcon.css'

/** Watched or not: a double tick when `on`, one tick in the middle when not. When `on` changes, the first tick moves aside and the
    second is drawn behind it (or goes back). */
export function WatchedIcon({ on, ...props }: IconProps & { on: boolean }) {
  return (
    <Icon {...props} data-watched={on}>
      <path className="kow-watched-first" d="M1.75 10.75l3.25 3.25 7-8" />
      <path className="kow-watched-second" pathLength={1} d="M9.25 13l1 1 7-8" />
    </Icon>
  )
}
