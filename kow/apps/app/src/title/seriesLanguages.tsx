import type { ReactNode } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { AudioIcon, SubtitlesIcon, useToast, type MenuEntry } from '@kow/shared'
import { loadPreference, savePreference, seriesLanguagesQuery } from '../queries/preferences'

type SeriesLanguagesDoc = { version: 1; audioLanguage?: string; subtitleLanguage?: string }
const docKey = (id: string) => `series-playback-${id}`
const key = (id: string) => ['series-playback', id]
const names = new Intl.DisplayNames(['en'], { type: 'language', fallback: 'none' })
const label = (code?: string) => {
  if (!code) return 'Use Account Default'
  try { return names.of(code) ?? code } catch { return code }
}
const pending = new Map<string, Promise<unknown>>()

async function load(id: string): Promise<SeriesLanguagesDoc> {
  await pending.get(id)?.catch(() => {})
  return (await loadPreference<SeriesLanguagesDoc>(docKey(id))) ?? { version: 1 }
}

/** Per-user defaults for every episode of this series, as two choices for the title's "…". None without a series, and while they are read. */
export function useSeriesLanguages(id: string | undefined): MenuEntry[] {
  const client = useQueryClient()
  const toast = useToast()
  const doc = useQuery({ queryKey: key(id ?? ''), queryFn: () => load(id ?? ''), staleTime: Infinity, enabled: !!id })
  const inventory = useQuery({ ...seriesLanguagesQuery(id ?? ''), enabled: !!id })
  if (!id || !doc.data || !inventory.data) return []
  const save = (field: 'audioLanguage' | 'subtitleLanguage', value?: string) => {
    const next: SeriesLanguagesDoc = { ...(client.getQueryData<SeriesLanguagesDoc>(key(id)) ?? { version: 1 }), [field]: value }
    void client.cancelQueries({ queryKey: key(id) })
    client.setQueryData(key(id), next)
    const write = (pending.get(id) ?? Promise.resolve()).catch(() => {}).then(() => savePreference(docKey(id), next))
    pending.set(id, write)
    void write.catch(() => { toast("Couldn't save series language defaults"); void client.invalidateQueries({ queryKey: key(id) }) }).finally(() => { if (pending.get(id) === write) pending.delete(id) })
  }
  const choice = (name: string, icon: ReactNode, field: 'audioLanguage' | 'subtitleLanguage'): MenuEntry => {
    const saved = doc.data[field]
    let selected = saved
    if (saved) { try { selected = new Intl.Locale(saved.replaceAll('_', '-')).language } catch { selected = saved.toLowerCase().split(/[-_]/)[0] } }
    const available = inventory.data[field === 'audioLanguage' ? 'audio' : 'subtitle']
    const missing = !!selected && !available.includes(selected)
    const rest = available.filter((code) => code !== 'en').map((code) => ({ code, name: label(code) })).sort((a, b) => a.name.localeCompare(b.name))
    return { label: name, icon, value: selected ? `${label(selected)}${missing ? ' (unavailable)' : ''}` : 'Default', items: [
      { label: 'Use Account Default', checked: !selected, onSelect: () => save(field) },
      ...(missing ? [{ label: `${label(selected)} (unavailable)`, checked: true, onSelect: () => {} }] : []),
      ...(available.includes('en') ? [{ label: 'English', checked: selected === 'en', onSelect: () => save(field, 'en') }] : []),
      ...(rest.length ? ['separator' as const] : []),
      ...rest.map(({ code, name: language }) => ({ label: language, checked: selected === code, onSelect: () => save(field, code) })),
    ] }
  }
  return [choice('Default Audio Language', <AudioIcon />, 'audioLanguage'), choice('Default Subtitle Language', <SubtitlesIcon />, 'subtitleLanguage')]
}
