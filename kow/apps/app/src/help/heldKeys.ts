import { useEffect, useState } from 'react'

const NAMES: Record<string, string> = {
  ' ': 'Space', Escape: 'Esc', ArrowLeft: '←', ArrowRight: '→', ArrowUp: '↑', ArrowDown: '↓',
}

/** The names a key press has in the lists of shortcuts. A shift that only makes the character (`?`) is not named. */
export function keyNames({ key, shiftKey }: Pick<KeyboardEvent, 'key' | 'shiftKey'>): string[] {
  const name = NAMES[key] ?? (key.length === 1 ? key.toUpperCase() : key)
  if (shiftKey && (key === 'Tab' || /^[a-z]$/i.test(key))) return [`⇧${name}`]
  return /^[1-9]$/.test(key) ? [name, '1–9'] : [name]
}

/** The keys that are down now, by their names in the lists. It only watches: the keys do what they always do. */
export function useHeldKeys(): ReadonlySet<string> {
  const [held, setHeld] = useState<ReadonlyMap<string, string[]>>(new Map())
  useEffect(() => {
    // By `code`: the character of a key changes when Shift is let go first.
    const down = (event: KeyboardEvent) => {
      if (event.repeat || event.ctrlKey || event.metaKey || event.altKey) return
      setHeld((now) => new Map(now).set(event.code, keyNames(event)))
    }
    const up = (event: KeyboardEvent) => setHeld((now) => {
      if (!now.has(event.code)) return now
      const next = new Map(now)
      next.delete(event.code)
      return next
    })
    // The window hears no key up once it lost the focus.
    const clear = () => setHeld(new Map())
    window.addEventListener('keydown', down, true)
    window.addEventListener('keyup', up, true)
    window.addEventListener('blur', clear)
    return () => {
      window.removeEventListener('keydown', down, true)
      window.removeEventListener('keyup', up, true)
      window.removeEventListener('blur', clear)
    }
  }, [])
  return new Set([...held.values()].flat())
}
