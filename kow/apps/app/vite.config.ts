import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'
import basicSsl from '@vitejs/plugin-basic-ssl'
import { layoutMediaPlugin } from '../../packages/shared/src/layoutMedia'
import app from './package.json' with { type: 'json' }
import { openingPlugin } from '../../packages/shared/src/opening/plugin'

// base "./" keeps asset URLs relative so dist/ works under any path (embedded in moss or in a
// static container). The router is a hash router for the same reason.
// Dev only: KOW_API_TARGET=http://127.0.0.1:8080 forwards API calls to a running moss, so the
// page and the API share an origin as they do in production (D2). /video is the stream and
// subtitle path: without it the dev server answers a manifest request with index.html.
const target = process.env.KOW_API_TARGET
// KOW_HTTPS=1 serves dev and preview over HTTPS with a self-signed certificate, for a phone whose
// browser refuses plain HTTP. The browser asks once to trust it.
const https = process.env.KOW_HTTPS === '1'
// KOWNIP_BUG_REPORTS=1 builds in the bug reports for testers (src/bug-reports/), as `./dev` and the :dev image do. A
// release is built without it, and then holds nothing of them.
const bugReports = process.env.KOWNIP_BUG_REPORTS === '1'

export default defineConfig({
  base: './',
  // False in tests too, so they see the release; a test of the bug reports turns it on.
  define: { __BUG_REPORTS__: JSON.stringify(bugReports && !process.env.VITEST), __APP_VERSION__: JSON.stringify(app.version) },
  css: { postcss: { plugins: [layoutMediaPlugin] } },
  build: { outDir: '../../dist/app', emptyOutDir: true },
  plugins: [react(), openingPlugin(), ...(https ? [basicSsl()] : [])],
  server: {
    // Listen on every interface so a phone on the same network can open the dev server.
    host: '0.0.0.0',
    port: 5174,
    // @kow/shared is consumed as source from packages/, above this app
    fs: { allow: ['../..'] },
    proxy: target
      ? {
          // ws: the Watch Party socket lives under /api. changeOrigin stays off so the Host header is
          // the dev origin: moss matches the socket Origin on host and port. xfwd sends
          // X-Forwarded-For, so moss sees the visitor's address and not this server's.
          '/api': { target, ws: true, xfwd: true },
          '/healthz': { target, xfwd: true },
          '/images': { target, xfwd: true },
          '/video': { target, xfwd: true },
          // Other apps read the library: /x serves the .strm export's streams, /dav the WebDAV
          // view of the library. /sabnzbd is the API that Sonarr and Radarr add Usenet downloads with.
          '/x': { target, xfwd: true },
          '/dav': { target, xfwd: true },
          '/sabnzbd': { target, xfwd: true },
          // The OIDC provider: discovery, keys, authorize, token and the rest.
          '/.well-known': { target, xfwd: true },
          '/oidc': { target, xfwd: true },
        }
      : undefined,
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test-setup.ts', '../../packages/shared/src/test-dialog.ts', '../../packages/shared/src/test-settle.ts', '../../packages/shared/src/test-storage.ts'],
    globals: false,
  },
})
