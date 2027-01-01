import { badgesOf, settingsIn, type BadgeFacts, type BadgePlace } from './model'
import { useBadgeSettings } from './settings'
import './badges.css'

/** The badges on a poster: put it in the poster's frame (`.poster-art`, `.lp-art`), after the picture. A title without one
    draws nothing. They are a picture only: `BadgeNames` says them. The settings page draws the same component.
    `place` is where the poster is, when the star rating has its own switch there. */
export function PosterBadges({ facts, place }: { facts: BadgeFacts | undefined; place?: BadgePlace }) {
  const { settings, known } = useBadgeSettings()
  const badges = known ? badgesOf(facts, settingsIn(settings, place)) : []
  if (!badges.length) return null
  return (
    <span className="pb" data-corner={settings.corner} data-look={settings.look} aria-hidden="true">
      <span className="pb-line">
        {badges.map((badge) => (
          <span key={badge.id} className="pb-badge" data-badge={badge.id}>
            {badge.id === 'rating' && <svg viewBox="0 0 12 12" focusable="false"><path d="M6 .9l1.55 3.3 3.55.46-2.6 2.5.66 3.58L6 8.98l-3.16 1.76.66-3.58L.9 4.66l3.55-.46z" /></svg>}
            {badge.text}
          </span>
        ))}
      </span>
    </span>
  )
}

/** What the badges of a title say, for a screen reader: put it in the card's link or button, after the title. */
export function BadgeNames({ facts, place }: { facts: BadgeFacts | undefined; place?: BadgePlace }) {
  const { settings, known } = useBadgeSettings()
  const badges = known ? badgesOf(facts, settingsIn(settings, place)) : []
  return badges.length ? <span className="pb-names">{badges.map((badge) => badge.label).join(', ')}</span> : null
}
