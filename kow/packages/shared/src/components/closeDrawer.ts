import { createContext } from 'react'

/** How a control inside a `Drawer` or a `Preview` closes it: the way its X does. */
export const CloseDrawer = createContext<() => void>(() => undefined)
