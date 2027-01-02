import { test } from 'node:test'
import { RuleTester } from 'eslint'
import kow from './rules.js'

RuleTester.describe = (_, run) => run()
RuleTester.it = test
const tester = new RuleTester({ languageOptions: { parserOptions: { ecmaFeatures: { jsx: true } } } })
const { rules } = kow

tester.run('no-raw-timer', rules['no-raw-timer'], {
  valid: ['clearTimeout(id)', 'clock.setTimeout(run, 5)', 'const a = useDebounced(text)'],
  invalid: ['setTimeout(run, 5)', 'window.setTimeout(run, 0)', 'requestAnimationFrame(draw)', 'globalThis.setInterval(run, 9)', 'window.requestIdleCallback(run)']
    .map((code) => ({ code, errors: [{ messageId: 'raw' }] })),
})

tester.run('label-before-icon', rules['label-before-icon'], {
  valid: [
    '<button className="btn"><span>Next</span><ChevronIcon /></button>',
    '<button className="btn primary"><AddIcon />Add</button>',
    '<button className="btn"><AddIcon /></button>',
    '<button className="icon-btn">Next<ChevronIcon /></button>',
  ],
  invalid: ['<button className="btn">Next<ChevronIcon /></button>', '<a className="btn primary lb-open">{label}<svg /></a>', '<a className={on ? "btn primary" : "btn"}>Open <OpenIcon /></a>']
    .map((code) => ({ code, errors: [{ messageId: 'bare' }] })),
})

tester.run('whole-background', rules['whole-background'], {
  valid: ['<i style={{ background: `${art} center / cover no-repeat` }} />', "<i style={{ backgroundImage: art, backgroundSize: 'cover' }} />"],
  invalid: ["<i style={{ background: art, backgroundSize: 'cover' }} />", "<i style={{ 'background': art, backgroundRepeat: 'no-repeat' }} />"]
    .map((code) => ({ code, errors: [{ messageId: 'mixed' }] })),
})

tester.run('disable-reason', rules['disable-reason'], {
  valid: ['// eslint-disable-next-line no-undef -- the page sets it\nrun()', '// a note about eslint-disable'],
  invalid: ['// eslint-disable-next-line no-undef\nrun()', '/* eslint-disable no-undef -- */\nrun()'].map((code) => ({ code, errors: [{ messageId: 'reason' }] })),
})

tester.run('title-case', rules['title-case'], {
  valid: [
    '<h2>Recent Jobs</h2>',
    '<Field label="Mount the Library at" />',
    '<button>What kownip Found</button>',
    '<Link to="/login">Sign in</Link>',
    // Sentences are no titles.
    '<ErrorPanel title="Could not load the jobs" />',
    '<Panel title="Couldn\'t load the jobs" />',
    '<h2>Delete this bug report?</h2>',
    '<Field label="Name" hint="Shown to everyone on this server" />',
    // A tooltip may be one too.
    '<span title="Set in the environment when kownip started" />',
    'const row = { label: nameThatAPersonGave }',
    'const query = { name: "start_time" }',
  ],
  invalid: [
    { code: '<h2>Recent jobs</h2>', output: '<h2>Recent Jobs</h2>' },
    { code: '<button type="button"><AddIcon /><span>Job details</span></button>', output: '<button type="button"><AddIcon /><span>Job Details</span></button>' },
    { code: 'const row = { id: "just_added", title: "Just added" }', output: 'const row = { id: "just_added", title: "Just Added" }' },
    { code: 'const STATE_LABEL = { partly: "Partly failed" }', output: 'const STATE_LABEL = { partly: "Partly Failed" }' },
    { code: '<Row label={on ? "Turn it off" : "Scan now"} />', output: '<Row label={on ? "Turn It Off" : "Scan now"} />'.replace('Scan now', 'Scan Now') },
    { code: '<Segmented options={["Compact", "Full width"]} />', output: '<Segmented options={["Compact", "Full Width"]} />' },
    { code: '<button>{`${verb} password`}</button>', output: '<button>{`${verb} Password`}</button>' },
    // A word that is put in with a small letter has no fix: the rule only names it.
    { code: 'const step = { title: `Add ${info.label.toLowerCase()} Condition` }', output: null },
    { code: '<button>{`Add ${n} ${n === 1 ? "library" : "Libraries"}`}</button>', output: null },
  ].map((test) => ({ ...test, errors: test.code.includes('Turn it') ? 2 : 1 })),
})

tester.run('press-on-click', rules['press-on-click'], {
  valid: [
    '<button onClick={open} />', '<Card onClick={open} />', '<div role="button" onClick={open} />', '<div data-press onClick={open} />',
    '<li data-press="parent" onClick={open} />', '<div className="drawer-backdrop" data-press="none" onClick={close} />', '<tr data-press={open ? "" : undefined} onClick={open} />',
  ],
  // The picture of an episode, a row of the episode table and the Now Playing card, as they were before the rule.
  invalid: ['<div className="td-th" data-material="tile" onClick={onSelect} />', '<tr onDoubleClick={onDetails} />', '<div className="wp-now" onClick={onOpen} role="presentation" />']
    .map((code) => ({ code, errors: [{ messageId: 'none' }] })),
})
