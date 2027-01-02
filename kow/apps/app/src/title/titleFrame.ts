// Where a title is drawn, for the parts inside it. Apart from TitleSheet.tsx, which draws those parts: they would import each other.
import { createContext, useContext } from 'react'
import { usePhoneLayout } from '@kow/shared'

/** What the title is drawn in: the phone's sheet or the tablet's page. Both draw no top bar and scroll by themselves. Null on a page of its
    own (a window with a mouse). */
export const InsideTitleSheet = createContext<'sheet' | 'page' | null>(null)
export const useInTitleSheet = () => useContext(InsideTitleSheet) !== null
/** The place at the top right of that sheet or page for the title's "…". */
export const PageActions = createContext<HTMLElement | null>(null)
/** The classes of the title's outermost element for where it is drawn. */
export const useTitleFrame = () => { const inside = useContext(InsideTitleSheet); return inside === 'page' ? ' td--sheet td--page' : inside ? ' td--sheet' : '' }
/** Whether the episodes are the rows of a touch screen: always in the sheet and on the page, which stay open when the device turns, and at phone width. */
export function useTitlePhone(): boolean {
  const narrow = usePhoneLayout()
  return useInTitleSheet() || narrow
}
