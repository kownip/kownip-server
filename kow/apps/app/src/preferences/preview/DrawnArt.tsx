import type { ReactNode } from 'react'
import './preview.css'

/** What stands on the sky of each scene, on a 100 x 150 board. A wide picture shows the middle of it, so that is where the
    subject is. */
const SCENES: ReactNode[] = [
  <><circle cx="66" cy="50" r="13" data-ink="light" /><path d="M0 98 Q24 74 52 92 T100 80 V150 H0Z" data-ink="mid" /><path d="M0 116 Q34 94 66 110 Q84 119 100 106 V150 H0Z" data-ink="deep" /></>,
  <><circle cx="38" cy="62" r="20" data-ink="light" /><path d="M0 100 Q40 72 100 98 V150 H0Z" data-ink="mid" /><path d="M0 122 Q58 92 100 118 V150 H0Z" data-ink="deep" /></>,
  <><path d="M50 40 L74 92 H50Z" data-ink="light" /><path d="M46 52 L28 92 H46Z" data-ink="light" /><path d="M22 97 H80 L70 108 H32Z" data-ink="deep" /><path d="M0 106 Q12 99 25 106 T50 106 T75 106 T100 106 V150 H0Z" data-ink="mid" /></>,
  <><path d="M-6 112 L34 46 L62 92 L74 74 L106 112 V150 H-6Z" data-ink="mid" /><path d="M34 46 L46 66 L36 62 L26 60Z" data-ink="light" /><path d="M0 116 Q50 100 100 116 V150 H0Z" data-ink="deep" /></>,
  <><circle cx="72" cy="44" r="9" data-ink="light" /><path d="M28 50 L46 104 H10Z M66 62 L82 108 H50Z" data-ink="mid" /><path d="M48 44 L68 110 H28Z M94 66 L108 112 H80Z" data-ink="deep" /><path d="M0 108 H100 V150 H0Z" data-ink="deep" /></>,
  <><path d="M6 76 H26 V150 H6Z M40 54 H62 V150 H40Z M74 68 H96 V150 H74Z" data-ink="mid" /><path d="M0 98 H16 V150 H0Z M22 88 H44 V150 H22Z M56 94 H78 V150 H56Z M84 104 H100 V150 H84Z" data-ink="deep" /><path d="M46 62 h4 v5 h-4Z M53 72 h4 v5 h-4Z M80 78 h4 v5 h-4Z M12 84 h4 v5 h-4Z" data-ink="light" /></>,
]

/** Drawn art for the previews: a poster or a wide still that is nobody's. It fills its parent and follows the colour theme.
    There are six scenes; a larger number starts again. Scene 1 is the bright one: use it to show that text on art stays readable. */
export function DrawnArt({ scene = 0 }: { scene?: number }) {
  const n = scene % SCENES.length
  return (
    <svg className="pf-drawn" data-scene={n} viewBox="0 0 100 150" preserveAspectRatio="xMidYMid slice" aria-hidden="true" focusable="false">
      {SCENES[n]}
    </svg>
  )
}
