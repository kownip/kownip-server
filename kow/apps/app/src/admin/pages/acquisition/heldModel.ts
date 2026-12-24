import type { HeldRelease } from '../../api/queries/downloads'
import { clock, daysAgo, when } from '../../dates'
import type { StatusTone } from './queueModel'

/** `2:05 PM` today, else `Dec 19, 2:10 AM`. */
export function heldTime(iso: string, now = new Date()): string {
  return daysAgo(iso, now) === 0 ? clock(iso) : when(iso, now)
}

const WHY: Record<HeldRelease['reason'], string> = {
  delay: 'For a better release',
  minimum_age: 'The post is too new',
  retry: 'The download did not start',
}

/** What a waiting release says in the queue: that it waits, until when and why. A download that did not start is tried
    again, with moss's reason. */
export function heldStatus(h: Pick<HeldRelease, 'reason' | 'due_at' | 'message'>, now = new Date()): { word: string; tone: StatusTone; detail: string } {
  const due = new Date(h.due_at) <= now
  const at = heldTime(h.due_at, now)
  const retry = h.reason === 'retry'
  return {
    word: retry ? `Trying again ${due ? 'now' : `at ${at}`}` : due ? 'Due now' : `Waiting until ${at}`,
    tone: retry ? 'warning' : 'muted',
    detail: (retry && h.message) || WHY[h.reason],
  }
}
