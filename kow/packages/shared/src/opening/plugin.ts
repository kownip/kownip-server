import { fileURLToPath } from 'node:url'
import { build, type Plugin } from 'vite'

const FOLDER = fileURLToPath(new URL('.', import.meta.url))

/** The opening as one small script with nothing to load. */
async function script(): Promise<string> {
  const result = await build({
    configFile: false, logLevel: 'error', envFile: false, publicDir: false,
    build: {
      write: false, minify: true, target: 'es2022',
      // Of a module that it imports it takes only what it uses (look.ts also has a React hook).
      rolldownOptions: { input: `${FOLDER}start.ts`, output: { format: 'iife' }, treeshake: { moduleSideEffects: false } },
    },
  })
  const chunks = (Array.isArray(result) ? result : [result]).flatMap((one) => ('output' in one ? one.output : []))
  const [chunk, ...others] = chunks.filter((part) => part.type === 'chunk')
  if (!chunk || others.length || chunk.imports.length) throw new Error('the opening must be one script with no imports')
  return chunk.code.replaceAll('</script', '<\\/script')
}

/** Puts the opening at the start of the page's body, and the style sheets after it: a sheet in the head holds back every picture of
    the page until it is there. The app still waits for them, because a module script runs after the sheets before it. */
export function openingPlugin(): Plugin {
  let code: Promise<string> | undefined
  return {
    name: 'kownip-opening',
    configureServer: (server) => {
      server.watcher.add(FOLDER) // Vite does not know these files: no module of the app imports them
      server.watcher.on('change', () => { code = undefined })
    },
    transformIndexHtml: {
      order: 'post',
      handler: async (html) => {
        code ??= script()
        const sheets = html.match(/<link rel="stylesheet"[^>]*>/g) ?? []
        const rest = sheets.reduce((page, sheet) => page.replace(sheet, ''), html)
        // A function, because `$` in a replacement text has a meaning.
        const start = `<body>\n    <script>${await code}</script>\n    ${sheets.join('\n    ')}`
        const page = rest.replace('<body>', () => start)
        if (page === rest) throw new Error('index.html has no <body> for the opening')
        return page
      },
    },
  }
}
