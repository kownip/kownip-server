import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { basename, dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'
import { CONTENT_ROLES, GLASS_ROLES, MATERIAL_PROPERTIES, MATERIAL_ROLES, materialToken } from './materials'

// Every theme is a CSS file next to glass.css. A new one is checked without touching this file.
const THEMES_DIR = join(dirname(fileURLToPath(import.meta.url)), '../tokens/themes')

// The recipe, and the only file allowed to paint a blur: a component selects a role instead. The rule
// covers every app (the admin folder is part of the app) as well as this package, so their `src` is scanned too.
const SRC_DIR = join(dirname(fileURLToPath(import.meta.url)), '..')
const RECIPE = join(SRC_DIR, 'materials', 'materials.css')
const REPO_DIR = join(SRC_DIR, '../../..')
const APPS_DIR = join(REPO_DIR, 'apps')
const SCAN_DIRS = [
  SRC_DIR,
  ...readdirSync(APPS_DIR).map((app) => join(APPS_DIR, app, 'src')).filter((dir) => existsSync(dir)),
]

const DECLARATION = /(--mat-[a-z0-9-]+)\s*:/g

const requiredTokens = MATERIAL_ROLES.flatMap((role) =>
  MATERIAL_PROPERTIES.map((prop) => materialToken(role, prop)),
)

/** What a theme is missing, and what it defines outside the contract. */
function checkTheme(css: string) {
  const declared = new Set<string>()
  for (const match of css.matchAll(DECLARATION)) {
    if (match[1]) declared.add(match[1])
  }
  const required = new Set<string>(requiredTokens)
  return {
    missing: requiredTokens.filter((token) => !declared.has(token)),
    unknown: [...declared].filter((token) => !required.has(token)),
  }
}

test('every theme under src/tokens/themes implements the whole material contract', () => {
  const themes = readdirSync(THEMES_DIR).filter((name) => name.endsWith('.css'))
  expect(themes.length).toBeGreaterThan(0)
  for (const name of themes) {
    const { missing, unknown } = checkTheme(readFileSync(join(THEMES_DIR, name), 'utf8'))
    expect(missing, `${name} is missing material tokens`).toEqual([])
    expect(unknown, `${name} defines tokens outside the contract`).toEqual([])
  }
})

test('a theme missing one required token is reported', () => {
  const sheetBlur = materialToken('sheet', 'blur')
  const css = requiredTokens
    .filter((token) => token !== sheetBlur)
    .map((token) => `${token}: x;`)
    .join('\n')
  expect(checkTheme(css)).toEqual({ missing: [sheetBlur], unknown: [] })
})

test('a --mat token outside the contract is reported', () => {
  const css = `${materialToken('panel', 'fill')}: x;\n--mat-panel-glow: x;`
  expect(checkTheme(css)).toEqual({ missing: expect.any(Array), unknown: ['--mat-panel-glow'] })
})

// A declaration, not a feature query: the `@supports not (backdrop-filter: ...)` preludes are fine.
const BLUR_DECLARATION = /(^|[;{])\s*(?:-webkit-)?backdrop-filter\s*:/

function cssFiles(dir: string): string[] {
  const out: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...cssFiles(path))
    else if (entry.name.endsWith('.css')) out.push(path)
  }
  return out
}

test('the two layers are the whole contract, chrome first', () => {
  expect([...GLASS_ROLES, ...CONTENT_ROLES]).toEqual([...MATERIAL_ROLES])
})

test('the recipe selects every role and reads its fill, blur, radius and fallback', () => {
  const css = readFileSync(RECIPE, 'utf8')
  for (const role of MATERIAL_ROLES) {
    expect(css, `materials.css has no rule for ${role}`).toContain(`[data-material="${role}"]`)
    for (const prop of ['fill', 'blur', 'radius', 'fallback'] as const) {
      expect(css, `materials.css does not read ${materialToken(role, prop)}`).toContain(materialToken(role, prop))
    }
  }
})

test('only the recipe declares a backdrop-filter (or a state marked material-allow)', () => {  // Backdrop blur is the recipe's job: a component selects a role, and a state that paints the same
  // blur itself says so with a `material-allow: <why>` comment on the declaration's line. Only the
  // control role's lit state, which MATERIALS.md keeps with its component, is allowed.
  const offenders: string[] = []
  for (const file of SCAN_DIRS.flatMap(cssFiles)) {
    if (file === RECIPE) continue
    const lines = readFileSync(file, 'utf8').split('\n')
    lines.forEach((line, index) => {
      const code = line.replace(/\/\*.*?\*\//g, '')
      const match = BLUR_DECLARATION.exec(code)
      if (!match) return
      const value = (code.slice(match.index + match[0].length).split(/[;}]/)[0] ?? '').trim()
      const allowed = line.includes('material-allow:') || value.startsWith('none')
      if (!allowed) offenders.push(`${relative(REPO_DIR, file)}:${index + 1}  ${line.trim()}`)
    })
  }
  expect(offenders, 'select a material role instead of copying a backdrop-filter').toEqual([])
})

test('every blur of glass follows the Blur strength preference', () => {
  const fixed: string[] = []
  const files = [...SCAN_DIRS.flatMap(cssFiles)]
  for (const file of files) {
    readFileSync(file, 'utf8').split('\n').forEach((line, index) => {
      const code = line.replace(/\/\*.*?\*\//g, '')
      if (code.includes('@supports') || !(BLUR_DECLARATION.test(code) || /--[a-z-]*blur\s*:/.test(code))) return
      if (/\bblur\((?!calc\([^)]*var\(--blur-scale\))/.test(code)) fixed.push(`${relative(REPO_DIR, file)}:${index + 1}  ${line.trim()}`)
    })
  }
  expect(fixed, 'multiply the radius by --blur-scale').toEqual([])
})

test('every blur outside the recipe goes away with Reduce transparency', () => {
  const kept: string[] = []
  for (const file of SCAN_DIRS.flatMap(cssFiles)) {
    if (file === RECIPE) continue
    const css = readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    for (const [, value] of css.matchAll(/[;{]\s*(?:-webkit-)?backdrop-filter\s*:\s*([^;}]+)/g)) {
      if (!/^none\b|^var\(--mat-(chrome|all)-live, .+\) var\(--mat-\1-solid, none\)$/.test(value!.trim())) kept.push(`${relative(REPO_DIR, file)}  ${value!.trim()}`)
    }
  }
  expect(kept, 'write var(--mat-all-live, <blur>) var(--mat-all-solid, none), see MATERIALS.md').toEqual([])
})

test('only the shared switches ask the device for less transparency or motion', () => {
  // The preferences can overrule the device, and a rule with a query of its own does not hear of them.
  const owners = ['materials/materials.css', 'look.ts', 'motion/reducedMotion.ts'].map((path) => join(SRC_DIR, path))
  const asking = SCAN_DIRS.flatMap((dir) => readdirSync(dir, { recursive: true, encoding: 'utf8' }).map((path) => join(dir, path)))
    .filter((path) => /\.(css|tsx?)$/.test(path) && !/\.test\.tsx?$/.test(path) && !owners.includes(path))
    .filter((path) => /prefers-reduced-(transparency|motion)\s*[:)]/.test(readFileSync(path, 'utf8')))
  expect(asking.map((path) => relative(REPO_DIR, path)), 'use the material flags (MATERIALS.md) or --dur-* and --reduced-animation (MOTION.md)').toEqual([])
})

test('nothing keeps a view-transition name at rest: it would cut the glass in it off from the page behind', () => {
  const named: string[] = []
  for (const file of SCAN_DIRS.flatMap(cssFiles)) {
    const css = readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    for (const [, selector, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      if (/view-transition-name:\s*(?!none)/.test(body!) && !/:root(?:\[data-|:is\(\[data-)/.test(selector!)) named.push(`${relative(REPO_DIR, file)}  ${selector!.trim()}`)
    }
  }
  expect(named).toEqual([])
})

test('the recipe flips to opaque for the attribute and respects Off', () => {
  const css = readFileSync(RECIPE, 'utf8')
  expect(css).toContain(':root[data-reduce-transparency="on"]')
  expect(css).toContain(':root:not([data-reduce-transparency="off"])')
  expect(css).not.toContain('@media (prefers-reduced-transparency: reduce) {\n  [data-material')
  const chrome = SCAN_DIRS.flatMap(cssFiles).filter((file) => ['Backdrop.css', 'Shell.css'].includes(basename(file)))
  expect(chrome.length, 'the chrome stylesheets are found').toBeGreaterThanOrEqual(2)
  for (const path of chrome) {
    const name = basename(path)
    const file = readFileSync(path, 'utf8')
    expect(file, `${name} keeps its own fallback query`).not.toContain('@supports not')
    expect(file, `${name} keeps its own fallback query`).not.toContain('prefers-reduced-transparency')
  }
})
