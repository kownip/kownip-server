// The frame of the calendar's pages: the top bar with Calendar current, and the page under it.
import type { ReactNode } from 'react'
import { ChromeProvider } from '../home/chrome'
import { TopBar } from '../home/page/TopBar'
import { tokensChrome } from '../home/TokensChrome'
import { useBackToMore } from '../phone/barPages'
import './Calendar.css'

export function CalendarFrame({ children }: { children: ReactNode }) {
  // On a phone without a tab of its own it is one step in from More.
  const back = useBackToMore('calendar')
  return (
    <ChromeProvider value={tokensChrome}>
      <div className="hm cal" data-skin="tokens">
        <TopBar current="calendar" onBack={back} />
        <main className="cal-main">{children}</main>
      </div>
    </ChromeProvider>
  )
}
