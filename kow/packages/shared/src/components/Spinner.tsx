import './Spinner.css'

/** Something that has no end to show: an arc that turns, or pulses in place under reduced motion. It is only a picture:
    put it beside words that say what is awaited, in a `role="status"` when the words arrive by themselves. */
export function Spinner() {
  return (
    <svg className="kow-spinner" viewBox="0 0 20 20" aria-hidden="true">
      <circle cx="10" cy="10" r="7" className="kow-spinner-track" />
      <path d="M10 3a7 7 0 0 1 7 7" />
    </svg>
  )
}
