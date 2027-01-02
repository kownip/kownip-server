// The shared controls come before every component, so a component's own size for a button wins. Keep this import first.
import '@kow/shared/controls.css'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { animateHistory, ErrorBoundary, installInputModality, installKeyboardInset, installLook, installPress, installScheme, installSheen, loadConfig } from '@kow/shared'
import { loadAdmin } from './adminChunk'
import { App } from './App'
import { installHeroScale } from './cardSize'
import { fitInstalledViewport } from './phone/installedViewport'
import { installStaleBuildReload } from './staleBuild'
import './styles.css'

const root = document.getElementById('root')
if (!root) throw new Error('missing #root')

installStaleBuildReload()
fitInstalledViewport()
installSheen()
installInputModality()
installPress()
installScheme()
installLook()
installKeyboardInset()
installHeroScale()
animateHistory((hash) => (hash.startsWith('#/admin') ? loadAdmin() : undefined))

void loadConfig().then(() => {
  createRoot(root).render(
    <StrictMode>
      <ErrorBoundary>
        <App />
      </ErrorBoundary>
    </StrictMode>,
  )
})
