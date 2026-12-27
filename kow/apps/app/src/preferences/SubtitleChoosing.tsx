import { Segmented, Select } from '@kow/shared'
import { usePlaybackDoc, type SubtitleMode } from './playbackDoc'

const MODES: [string, SubtitleMode][] = [['Off', 'off'], ['Foreign audio', 'foreign_only'], ['Always', 'always']]
const names = new Intl.DisplayNames(['en'], { type: 'language', fallback: 'none' })
const languages = Array.from({ length: 26 * 26 }, (_, i) => String.fromCharCode(97 + Math.floor(i / 26), 97 + i % 26))
  .flatMap((code) => { const name = names.of(code); return name ? [{ code, name }] : [] })
  .sort((a, b) => a.name.localeCompare(b.name))

/** When subtitles turn on by themselves. */
export function SubtitleMode() {
  const { doc, loading, saving, save } = usePlaybackDoc()
  const value = MODES.find(([, m]) => m === doc?.subtitles?.mode)?.[0] ?? MODES[0]![0]
  return <Segmented label="Show subtitles" options={MODES.map(([l]) => l)} value={value} disabled={loading || saving}
    onChange={(v) => save({ subtitles: { mode: MODES.find(([l]) => l === v)![1] } })} />
}

/** A language menu shared by the account's audio and subtitle settings. */
function LanguageSelect({ value, disabled, allowOriginal = false, onChange }: { value: string; disabled: boolean; allowOriginal?: boolean; onChange: (code: string) => void }) {
  const label = value === 'original' ? 'Original' : value === 'none' ? 'None' : languages.find(({ code }) => code === value)?.name ?? (value || 'Choose a language')
  return <Select name="Preferred language" value={label} hideName disabled={disabled}
    items={[
      ...(allowOriginal ? [{ label: 'Original', checked: value === 'original', onSelect: () => onChange('original') }] : []),
      { label: 'English', checked: value === 'en', onSelect: () => onChange('en') },
      'separator',
      ...languages.filter(({ code }) => code !== 'en').map(({ code, name }) => ({ label: name, checked: code === value, onSelect: () => onChange(code) })),
    ]} />
}

/** The language moss prefers for the sound. `none`, which this menu saved before, starts in the original language too. */
export function AudioLanguage() {
  const { doc, loading, saving, save } = usePlaybackDoc()
  return <LanguageSelect value={doc?.audio?.language === 'none' ? 'original' : doc?.audio?.language ?? ''} disabled={loading || saving} allowOriginal
    onChange={(audio) => save({ audio })} />
}

/** The language moss prefers when choosing a subtitle track. */
export function SubtitleLanguage() {
  const { doc, loading, saving, save } = usePlaybackDoc()
  return <LanguageSelect value={doc?.subtitles?.language ?? ''}
    disabled={loading || saving || !doc?.subtitles?.mode || doc.subtitles.mode === 'off'}
    onChange={(language) => save({ subtitles: { language } })} />
}
