import { Keycap } from '@kow/shared'
import './KeyboardTip.css'

export const TIP_VISIBLE_MS = 8000

export type TipKind = 'poster' | 'episode'

/** The same example and formatting are used by the live tip and its preferences preview. */
export function KeypressTipContent({ kind }: { kind: TipKind }) {
  return <>{kind === 'poster' && <><Keycap>Space</Keycap> opens the title <b aria-hidden="true">·</b> </>}{kind === 'episode' && <><Keycap>Space</Keycap> opens the episode <b aria-hidden="true">·</b> </>}<Keycap>Enter</Keycap> plays</>
}
