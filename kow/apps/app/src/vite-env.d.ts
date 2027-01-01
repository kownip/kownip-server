/// <reference types="vite/client" />

/** Whether this build holds the bug reports for testers (vite.config.ts). Write it out at each use and load the feature
    with `import()` behind it: the bundler then drops all of it from a release. */
declare const __BUG_REPORTS__: boolean

/** The version of this web app, from its package.json. */
declare const __APP_VERSION__: string
