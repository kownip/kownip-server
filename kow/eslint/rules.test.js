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
