import { Segmented, localSubtitleStyleStore, useSubtitleStyle } from '@kow/shared'

const YOURS = 'Your Style'
const FILES = 'File’s Own Look'

/** Whether an ASS or SSA file is drawn in the viewer's subtitle style or the way its author made it. The player reads it. */
export function EmbeddedStyle() {
  const { style, setAccount } = useSubtitleStyle(localSubtitleStyleStore)
  return (
    <Segmented
      label="Override Embedded Styling"
      options={[YOURS, FILES]}
      value={style.overrideEmbedded ? YOURS : FILES}
      onChange={(v) => setAccount({ overrideEmbedded: v === YOURS })}
    />
  )
}
