// Finds files that import each other, also through other files. What such a file reads while it loads can still be undefined, and it
// depends on which file came first, so it breaks far from the change that caused it. `import type` does not count: it is gone at run time.
// Run by `npm run lint`. Usage: node eslint/import-circles.js [folder of sources...]
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import ts from 'typescript'

const SOURCE = /(?<!\.d)\.tsx?$/
const typesOnly = (statement) => {
  const clause = statement.importClause ?? statement.exportClause
  const names = clause?.name ? undefined : (clause?.namedBindings ?? clause)?.elements
  return statement.isTypeOnly || statement.importClause?.isTypeOnly || (names?.length > 0 && names.every((name) => name.isTypeOnly))
}

/** The relative paths that a file imports at run time. */
export const importsOf = (name, text) => ts.createSourceFile(name, text, ts.ScriptTarget.Latest).statements
  .filter((s) => (ts.isImportDeclaration(s) || ts.isExportDeclaration(s)) && s.moduleSpecifier?.text.startsWith('.') && !typesOnly(s))
  .map((s) => s.moduleSpecifier.text)

/** Each group of files that reach each other. `graph`: a file and the files it imports. */
export function circles(graph) {
  const order = new Map(), low = new Map(), open = [], found = []
  const visit = (file) => {
    order.set(file, order.size)
    low.set(file, order.get(file))
    open.push(file)
    for (const next of graph.get(file)) {
      if (!order.has(next)) visit(next)
      if (open.includes(next)) low.set(file, Math.min(low.get(file), low.get(next)))
    }
    if (low.get(file) !== order.get(file)) return
    const group = open.splice(open.indexOf(file))
    if (group.length > 1 || graph.get(file).includes(file)) found.push(group)
  }
  for (const file of graph.keys()) if (!order.has(file)) visit(file)
  return found
}

export function graphOf(folders) {
  const files = new Set(folders.flatMap((folder) => readdirSync(folder, { recursive: true }).filter((f) => SOURCE.test(f)).map((f) => resolve(folder, f))))
  const find = (from, path) => ['', '.ts', '.tsx', '/index.ts', '/index.tsx'].map((end) => join(dirname(from), path) + end).find((f) => files.has(f))
  return new Map([...files].map((file) => [file, importsOf(file, readFileSync(file, 'utf8')).map((path) => find(file, path)).filter(Boolean)]))
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const folders = process.argv.slice(2)
  const graph = graphOf(folders.length ? folders : ['apps/app/src', 'packages/shared/src'])
  const found = circles(graph)
  for (const group of found) console.error(`These files import each other:\n${group.map((f) => `  ${relative('.', f)}`).join('\n')}\nMove what they share into a file of its own.\n`)
  if (!graph.size) console.error('No source files found.')
  process.exitCode = found.length || !graph.size ? 1 : 0
}
