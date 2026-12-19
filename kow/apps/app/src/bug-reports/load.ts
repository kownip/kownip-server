import { lazy } from 'react'

/** The bug button with its form, in a chunk of its own; null in a build without the bug reports. */
export const BugButton = __BUG_REPORTS__ ? lazy(() => import('./BugButton')) : null
