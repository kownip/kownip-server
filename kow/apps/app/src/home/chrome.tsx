import { createContext, useContext, type ReactNode } from 'react'

/** The few pieces of chrome the Home page is built from. A skin supplies each one: the tokens skin
    uses the shared Glass material roles, the glass skin uses a liquid-glass-js lens. The page itself
    never knows which. */
export interface Chrome {
  /** The skin's name, for the page's own `data-skin`. */
  skin: 'tokens'
  /** The floating header strip. */
  Bar: (p: { children: ReactNode }) => ReactNode
  /** A floating panel (search, menus). */
  Pane: (p: { children: ReactNode; wide?: boolean }) => ReactNode
  /** A round icon button. */
  Round: (p: { children: ReactNode; label: string; onClick?: () => void; expanded?: boolean; dot?: boolean }) => ReactNode
}

const ChromeContext = createContext<Chrome | null>(null)
export const ChromeProvider = ChromeContext.Provider

export function useChrome(): Chrome {
  const c = useContext(ChromeContext)
  if (!c) throw new Error('Home chrome is missing')
  return c
}
