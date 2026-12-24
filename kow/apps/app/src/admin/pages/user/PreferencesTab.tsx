import { useMemo } from 'react'
import { ErrorPanel, SkeletonBar } from '@kow/shared'
import { useLibraries } from '../../api/queries/libraries'
import { useUserPreferences } from '../../api/queries/users'
import { Rows } from '../../components/Rows'
import { Card, CardEmpty } from '../insights/InsightsParts'
import { preferenceSections } from './preferencesModel'
import type { UserTabProps } from './userTabs'
import { momentText } from '../../dates'
import './PreferencesTab.css'

/** What the user saved, read only. The user changes it in their own Preferences. */
export function PreferencesTab({ user }: UserTabProps) {
  const prefs = useUserPreferences(user.id)
  const libraries = useLibraries()
  const names = useMemo(
    () => (libraries.data ? new Map(libraries.data.items.map((l) => [l.id, l.name])) : null),
    [libraries.data],
  )
  const sections = useMemo(() => (prefs.data ? preferenceSections(prefs.data, names) : []), [prefs.data, names])

  if (prefs.isError) return <ErrorPanel error={prefs.error} title="Could not load the preferences" onRetry={() => void prefs.refetch()} />
  if (prefs.isPending || libraries.isPending) {
    return (
      <div className="usr-prefs" role="status" aria-label="Loading the preferences" aria-busy="true">
        <SkeletonBar className="ins-sk-line" />
        <SkeletonBar className="ins-sk-chart" />
        <SkeletonBar className="ins-sk-chart" />
      </div>
    )
  }

  return (
    <div className="usr-prefs">
      <p className="ins-about">This is what {user.display_name} saved. You cannot change it here.</p>
      {sections.length === 0 ? (
        <Card title="Preferences">
          <CardEmpty>{user.display_name} has not saved a preference and uses the defaults.</CardEmpty>
        </Card>
      ) : (
        sections.map((s) => (
          <Card key={s.area} title={s.area} about={s.changedAt ? `Last changed ${momentText(s.changedAt)}` : undefined}>
            {s.lines.length > 0 && (
              <Rows label={s.area}>
                {s.lines.map((l, i) => (
                  <li key={`${l.label}:${i}`} className="usr-pref">
                    <span className="usr-pref-label">{l.label}</span>
                    <span className="usr-pref-value">{l.value}</span>
                  </li>
                ))}
              </Rows>
            )}
            {s.note && <p className="ins-about">{s.note}</p>}
          </Card>
        ))
      )}
    </div>
  )
}
