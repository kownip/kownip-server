import assert from 'node:assert/strict'
import { test } from 'node:test'
import { holder } from './claim-issue.mjs'

const by = (body, author_association = 'MEMBER') => ({ body, author_association })
const claim = (branch) => by(`Claimed. Branch: \`${branch}\`.`)
const release = (branch) => by(`Released. Branch: \`${branch}\`.`)

test('the first of two claims has the issue, and the second one gets nothing when it steps back', () => {
  assert.equal(holder([claim('a'), claim('b')]), 'a')
  assert.equal(holder([claim('a'), claim('b'), release('b')]), 'a')
})
test('an issue without a claim, or with one that was given back, is free', () => {
  assert.equal(holder([by('I also see this.')]), undefined)
  assert.equal(holder([claim('a'), release('a')]), undefined)
  assert.equal(holder([claim('a'), release('a'), claim('b')]), 'b')
})
test('a claim of somebody outside the team does not count', () => {
  assert.equal(holder([by('Claimed. Branch: `x`.', 'NONE'), claim('a')]), 'a')
})
