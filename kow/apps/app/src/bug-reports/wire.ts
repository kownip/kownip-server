// What moss answers under /api/v1/admin/bug-reports. Written by hand: the routes are only in builds for testers, so they
// are not in the API spec, which ships with every release. moss checks these shapes in crates/admin/src/bug_reports/tests.rs.

export type BugStatus = 'open' | 'done'

export interface BugPerson { id: string; name: string }

/** Where the tester was when they started the report. */
export interface BugContext { page: string; version: string; window: string; browser: string }

export interface BugMessage { id: string; author: BugPerson; at: string; text: string; images: string[] }

interface BugBase {
  id: string
  /** The short number people use (#12). */
  number: number
  title: string
  status: BugStatus
  created_at: string
  updated_at: string
  reporter: BugPerson
  context: BugContext
}

export interface BugTicket extends BugBase { messages: BugMessage[] }

/** A ticket in the list: how many messages it has, and its first image. */
export interface BugSummary extends BugBase { messages: number; image: string | null }

export interface BugList { items: BugSummary[]; open: number; done: number }

/** A message that is not sent yet. `id` becomes the id of the ticket or the message. */
export interface BugDraft { id: string; text: string; images: string[]; context: BugContext; editor: string; edited_at: number }

/** The text of a draft. `editor` names the open form and `edited_at` (ms) is when it last changed: moss ignores an older
    save of the same form that arrives late. */
export interface BugDraftText { text: string; context: BugContext; editor: string; edited_at: number }

/** The draft for a new report; a reply's slot is its ticket's id. */
export const NEW_REPORT = 'new'

export const MAX_TEXT = 20_000
export const MAX_TITLE = 120
export const MAX_IMAGES = 20
export const MAX_IMAGE_BYTES = 15 * 1024 * 1024
export const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif']

export const NO_CONTEXT: BugContext = { page: '', version: '', window: '', browser: '' }
