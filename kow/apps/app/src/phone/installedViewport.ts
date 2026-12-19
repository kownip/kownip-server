/** The iPhone's installed app (Add to Home Screen) draws down to the screen's edge, under the home indicator. iOS gives
    the safe area insets that the layout keeps clear of only with `viewport-fit=cover`. Safari's own window keeps the
    plain viewport. Landscape does too: iOS then keeps the page clear of the camera at the side. */
export function fitInstalledViewport() {
  if (!(navigator as { standalone?: boolean }).standalone) return
  const meta = document.querySelector<HTMLMetaElement>('meta[name="viewport"]')
  if (!meta) return
  const plain = meta.content
  const portrait = window.matchMedia('(orientation: portrait)')
  const fit = () => { meta.content = portrait.matches ? `${plain}, viewport-fit=cover` : plain }
  fit()
  portrait.addEventListener('change', fit)
}
