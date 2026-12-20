import { Fragment, type ComponentProps } from 'react'

/** The app's navigation modifier: Option on Apple platforms, Alt elsewhere. */
export function shortcutModifier() {
  return /Mac|iPhone|iPad/.test(navigator.platform) ? '⌥' : 'Alt'
}

/** A single key or chord, drawn as a raised key, the same throughout the app. `pressed`: the key is held down, so it sinks. */
export function Keycap({ className, pressed, ...props }: ComponentProps<'kbd'> & { pressed?: boolean }) {
  return <kbd {...props} data-pressed={pressed || undefined} className={['keycap', className].filter(Boolean).join(' ')} />
}

/** Each key is a keycap of its own; what is between them ("then", "/", "·" or a space) stays outside. The keys in `held` are
    drawn pressed. */
export function KeyboardShortcut({ keys, held }: { keys: string; held?: ReadonlySet<string> }) {
  // A lone "/" is a key; one with a space on each side is a separator.
  return <>{keys.split(/( then | \/ | · | )/).map((part, index) =>
    index % 2 ? <Fragment key={index}>{part}</Fragment> : <Keycap key={index} pressed={held?.has(part)}>{part}</Keycap>,
  )}</>
}
