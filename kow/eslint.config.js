import js from '@eslint/js'
import globals from 'globals'
import tseslint from 'typescript-eslint'
import reactHooks from 'eslint-plugin-react-hooks'
import jsxA11y from 'eslint-plugin-jsx-a11y'
import kow from './eslint/rules.js'

const sharedBarrel = {
  group: ['@kow/shared/*', '!@kow/shared/styles.css', '!@kow/shared/controls.css', '**/packages/shared/**', '**/shared/src/**'],
  message: 'Import from the @kow/shared barrel, not from a file under it.',
}

const noApp = { group: ['@kow/app', '@kow/admin', '**/apps/**', '**/app/src/**'], message: 'shared must not depend on an app.' }
const adminChunk = {
  group: ['**/admin', '**/admin/**', './admin', './admin/**', '@kow/admin', '@kow/admin/*'],
  message: 'Load the admin folder only through adminChunk.ts (dynamic import), so it stays in its own chunk.',
}
// Everything that sends a call to moss or builds the address of one.
const mossCalls = {
  importNames: ['api', 'apiUrl', 'apiWithStatus', 'requestWithStatus', 'fetchOrNetworkError', 'readEventStream'],
  message: 'Call moss from a queries/ folder (or packages/shared/src/api), and import the query or the function from there.',
}
const appCalls = { name: '@kow/shared', ...mossCalls }

export default tseslint.config(
  { ignores: ['**/dist', 'packages/shared/src/api/schema.d.ts', 'e2e/.state', 'playwright-report'] },
  {
    files: ['**/*.{ts,tsx}'],
    extends: [
      js.configs.recommended,
      ...tseslint.configs.recommended,
      reactHooks.configs.flat.recommended,
      jsxA11y.flatConfigs.recommended,
    ],
    languageOptions: { globals: globals.browser },
  },
  // KOW's own rules (eslint/rules.js). The violations that were there first are counted in eslint-suppressions.json: a new one
  // fails, and so does a count that is too high. After you remove one, run `npx eslint . --prune-suppressions`.
  {
    files: ['{apps/app,packages/shared}/src/**/*.{ts,tsx}'],
    ignores: ['**/*.test.{ts,tsx}'],
    plugins: { kow },
    linterOptions: { reportUnusedDisableDirectives: 'error' },
    rules: { 'kow/no-raw-timer': 'error', 'kow/label-before-icon': 'error', 'kow/whole-background': 'error', 'kow/disable-reason': 'error', 'kow/title-case': 'error', 'kow/press-on-click': 'error' },
  },
  // The named helpers for time are where a timer may be.
  { files: ['packages/shared/src/time/**'], rules: { 'kow/no-raw-timer': 'off' } },
  // shared is reached through its barrel, and shared never reaches an app.
  // Viewer code reaches the admin folder only through the dynamic import() in adminChunk.ts: a static
  // import would put the portal in the main bundle, so a viewer would download it.
  {
    files: ['apps/app/src/**/*.{ts,tsx}'],
    ignores: ['apps/app/src/admin/**'],
    rules: { 'no-restricted-imports': ['error', { paths: [appCalls], patterns: [adminChunk, sharedBarrel] }] },
  },
  {
    files: ['apps/app/src/admin/**/*.{ts,tsx}'],
    rules: { 'no-restricted-imports': ['error', { paths: [appCalls], patterns: [sharedBarrel] }] },
  },
  // One look for dates in the portal. insightsModel works out the days of any zone with Intl; it shows none itself.
  {
    files: ['apps/app/src/admin/**/*.{ts,tsx}'],
    ignores: ['**/*.test.{ts,tsx}', 'apps/app/src/admin/dates.ts', 'apps/app/src/admin/pages/insights/insightsModel.ts'],
    rules: {
      'no-restricted-syntax': ['error', ...[
        'CallExpression[callee.property.name=/^toLocale(Date|Time)String$/]',
        "CallExpression[callee.property.name='toLocaleString'][callee.object.type='NewExpression'][callee.object.callee.name='Date']",
        "MemberExpression[object.name='Intl'][property.name='DateTimeFormat']",
        'TemplateLiteral CallExpression[callee.property.name=/^get(UTC)?(Month|Date|FullYear|Hours|Minutes)$/]',
      ].map((selector) => ({ selector, message: 'Write a date or a time with admin/dates.ts.' }))],
    },
  },
  // Only the queries/ folders call moss. A later block replaces the rule of an earlier one, so these two repeat the rest.
  {
    files: ['apps/app/src/queries/**/*.{ts,tsx}'],
    rules: { 'no-restricted-imports': ['error', { patterns: [adminChunk, sharedBarrel] }] },
  },
  {
    files: ['apps/app/src/admin/api/queries/**/*.{ts,tsx}'],
    rules: { 'no-restricted-imports': ['error', { patterns: [sharedBarrel] }] },
  },
  {
    files: ['packages/shared/**/*.{ts,tsx}'],
    rules: { 'no-restricted-imports': ['error', { patterns: [noApp] }] },
  },
  // In shared only src/api calls moss. The barrel exports the calls for the apps' queries/ folders.
  {
    files: ['packages/shared/src/**/*.{ts,tsx}'],
    ignores: ['packages/shared/src/api/**', 'packages/shared/src/index.ts'],
    rules: { 'no-restricted-imports': ['error', { patterns: [noApp, { group: ['**/api/*'], ...mossCalls }] }] },
  },
  // The browser suite runs in Node (the setup and the helpers); its page callbacks are strings or small functions.
  {
    files: ['e2e/**/*.ts', 'playwright.config.ts'],
    languageOptions: { globals: { ...globals.node, ...globals.browser } },
    // Playwright fixtures must destructure their arguments, and their `use` callback is not a React hook.
    rules: { 'no-empty-pattern': 'off', 'react-hooks/rules-of-hooks': 'off' },
  },
)
