import { Segmented, useStored } from '@kow/shared'
import { CARD_SIZE, CARD_SIZES, type CardSize } from '../cardSize'

const LABELS: Record<CardSize, string> = { compact: 'Compact', medium: 'Medium', large: 'Large', 'x-large': 'X-Large' }

/** The poster size on Home and in a library. It follows the user to other devices. */
export function PosterSize() {
  const [size, setSize] = useStored(CARD_SIZE)
  return (
    <Segmented
      label="Poster Size"
      options={CARD_SIZES.map((s) => LABELS[s])}
      value={LABELS[size]}
      onChange={(v) => setSize(CARD_SIZES.find((s) => LABELS[s] === v)!)}
    />
  )
}
