// The rules of KOW that a person would else have to remember. Each message says what to do instead. A correction that comes up
// twice in a review becomes a rule here (or a test next to the code, for CSS), not a line in a document.

import { titleCase } from '../packages/shared/src/titleCase.ts'

const TIMERS = new Set(['setTimeout', 'setInterval', 'requestAnimationFrame', 'requestIdleCallback'])
const GLOBALS = new Set(['window', 'globalThis', 'self'])

const noRawTimer = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      raw: '`{{name}}` here usually hides the event you want. Wait for that event: a ResizeObserver for a layout, `afterTransition` for a '
        + 'transition, `animation.finished` for an animation, an effect for a state. To wait for a pause in the typing use `useDebounced`, to show '
        + 'something for a moment use `useBrief`, to move something use `glide`. If time itself is the point and none of these fits, '
        + 'add a named helper in packages/shared/src/time/. Do not add to eslint-suppressions.json.',
    },
  },
  create: (context) => ({
    CallExpression(node) {
      const { callee } = node
      const name = callee.type === 'Identifier' ? callee.name
        : callee.type === 'MemberExpression' && !callee.computed && callee.object.type === 'Identifier' && GLOBALS.has(callee.object.name) ? callee.property.name
        : undefined
      if (TIMERS.has(name)) context.report({ node, messageId: 'raw', data: { name } })
    },
  }),
}

/** The class names that are written out in a className, also in a template or a condition. */
const classText = (opening, source) => {
  const attribute = opening.attributes.find((a) => a.type === 'JSXAttribute' && a.name.name === 'className')
  return attribute?.value ? source.getText(attribute.value) : ''
}
const isIcon = (node) => node.type === 'JSXElement' && node.openingElement.name.type === 'JSXIdentifier' && /^(svg|.*Icon)$/.test(node.openingElement.name.name)

const labelBeforeIcon = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      bare: 'Put the label before this icon in a <span>. CSS does not see bare text, so the button takes the icon for its first child and puts the '
        + 'narrow space at the wrong end (controls.css, `.btn:where(:has(> svg...))`).',
    },
  },
  create: (context) => ({
    JSXElement(node) {
      if (!/(^|[\s"'`{])btn(?=[\s"'`}]|$)/.test(classText(node.openingElement, context.sourceCode))) return
      const children = node.children.filter((c) => !(c.type === 'JSXText' && !c.value.trim()))
      const last = children.at(-1)
      if (!last || !isIcon(last) || children.slice(0, -1).some((c) => c.type === 'JSXElement')) return
      if (children.length > 1) context.report({ node: last, messageId: 'bare' })
    },
  }),
}

const keyOf = (property) => (property.type === 'Property' && !property.computed ? property.key.name ?? property.key.value : undefined)

const wholeBackground = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      mixed: 'Write `{{name}}` into the `background` value, or use `backgroundImage`. On an update React writes only the changed `background`, and '
        + 'that resets `{{name}}`: the picture is then drawn as tiles.',
    },
  },
  create: (context) => ({
    ObjectExpression(node) {
      if (!node.properties.some((p) => keyOf(p) === 'background')) return
      for (const p of node.properties) {
        const name = keyOf(p)
        if (/^background[A-Z]/.test(name ?? '')) context.report({ node: p, messageId: 'mixed', data: { name } })
      }
    },
  }),
}

const disableReason = {
  meta: {
    type: 'problem',
    schema: [],
    messages: { reason: 'Say why this rule is wrong here: `eslint-disable-next-line <rule> -- <reason>`. If it is right, fix the code.' },
  },
  create: (context) => ({
    Program() {
      for (const comment of context.sourceCode.getAllComments()) {
        if (/^\s*eslint-disable/.test(comment.value) && !/\s--\s+\S/.test(comment.value)) context.report({ loc: comment.loc, messageId: 'reason' })
      }
    },
  }),
}

// What the press (packages/shared/src/motion/pressable.ts) finds by itself: these elements, and an element with one of these roles.
const PRESSED_TAGS = new Set(['a', 'button', 'summary', 'input', 'select', 'textarea', 'label'])
const PRESSED_ROLES = new Set(['button', 'link', 'tab', 'switch', 'checkbox', 'radio', 'option', 'menuitem', 'menuitemradio', 'menuitemcheckbox'])

const pressOnClick = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      none: 'A click on this <{{tag}}> shows no press. Use a <button>, or add `data-press` (the element is pressed in), `data-press="parent"` (the '
        + 'element around it is) or `data-press="none"` (a backdrop, a picture: nothing to press). See "The press" in MOTION.md.',
    },
  },
  create: (context) => ({
    JSXOpeningElement(node) {
      const tag = node.name.type === 'JSXIdentifier' ? node.name.name : ''
      if (!/^[a-z]/.test(tag) || PRESSED_TAGS.has(tag)) return
      const find = (name) => node.attributes.find((a) => a.type === 'JSXAttribute' && a.name.name === name)
      if (!find('onClick') && !find('onDoubleClick')) return
      if (find('data-press') || PRESSED_ROLES.has(find('role')?.value?.value)) return
      context.report({ node, messageId: 'none', data: { tag } })
    },
  }),
}

// Where the text is a title: a heading, the name of a field or a column, a button, a choice, and these props and keys.
const TITLE_TAGS = /^(h[1-6]|label|legend|dt|th|option|button|summary|a|Link|HeroButton|Tip|FoldToggle|Crumb|Pill|Arrow)$/
const TITLE_PROPS = new Set(['aria-label', 'name', 'options', 'term', 'cancelLabel', 'title', 'label', 'heading', 'header', 'confirmLabel', 'triggerLabel', 'linkLabel'])
/** Titles that may be built around a value: `Rename files in ${name}`. The other ones, such as `aria-label`, then describe a thing. */
const BUILT_TITLES = new Set(['title', 'heading', 'header', 'confirmLabel'])
const TITLE_KEYS = new Set(['name', 'word', 'title', 'label', 'heading', 'header'])
/** Small functions that make a setting, a choice, a widget or a button from its name: `choice('aspect', 'Aspect Ratio', …)`. */
const TITLE_MAKERS = /^(choice|toggle|slider|planned|soon|figure|chart|list|button|next|join|section|field)$/
/** A constant that holds a title, or a table of titles by key: `const STATE_LABEL = { failed: 'Failed' }`. */
const TITLE_TABLES = /(labels?|titles?|names?|headers|kind_word)$/i
// What these show is a message, and a message is a sentence.
const MESSAGES = /^(ErrorPanel|EmptyState|CardEmpty|FormNotice|ErrorState)$/
/** A sentence: a question, "Couldn't load the queue", "No job matches this view" (but "No Limit" is a title). Also text that does not
    start as a title. */
const isSentence = (text) => /[.?!:;]$|[.?!;] |(can't|cannot|could not|couldn't) |^(Could ?n[o']t|Can'?t|Cannot|Nothing|Nobody|Never) /.test(text)
  || (/^(No|Not) /.test(text) && text.split(' ').length > 3) || !/^[A-Z]/.test(text)

const titleCaseRule = {
  meta: {
    type: 'problem',
    fixable: 'code',
    schema: [],
    messages: {
      title: 'A title is in Title Case: "{{wanted}}". `npx eslint --fix` writes it. That counts for each name of a page, a section, a setting, '
        + 'a field, a button and a choice; notes, errors and messages are sentences. Text that only looks like a title: '
        + '`eslint-disable-next-line kow/title-case -- <why it is none>`.',
      word: 'A title is in Title Case, and this word of it starts with a small letter. Write it with a capital, or put the title in `titleCase()` from `@kow/shared`.',
    },
  },
  create: (context) => {
    const check = (node, text) => {
      const trimmed = text.replace(/\s+/g, ' ').trim()
      if (isSentence(trimmed)) return
      const wanted = titleCase(trimmed)
      if (wanted === trimmed) return
      context.report({
        node, messageId: 'title', data: { wanted },
        fix: (fixer) => {
          const raw = context.sourceCode.getText(node)
          // Title case changes only the first letters, so the spaces and the quotes stay as they are.
          const words = wanted.split(' ')
          let at = 0
          let out = raw
          for (const word of trimmed.split(' ')) {
            const found = out.indexOf(word, at)
            if (found < 0) return null
            out = out.slice(0, found) + words.shift() + out.slice(found + word.length)
            at = found + word.length
          }
          return fixer.replaceText(node, out)
        },
      })
    }
    /** A title around values: each value counts as one word that stays as it is. */
    const checkBuilt = (node) => {
      const whole = node.quasis.map((q) => q.value.cooked).join('\u2026')
      if (isSentence(whole.replaceAll('\u2026', 'X'))) return
      for (const value of node.expressions) {
        const lowered = value.type === 'CallExpression' && value.callee.type === 'MemberExpression' && value.callee.property.name === 'toLowerCase'
        const choices = value.type === 'ConditionalExpression' ? [value.consequent, value.alternate] : []
        if (lowered || choices.some((c) => c.type === 'Literal' && /^[a-z]/.test(c.value) && titleCase(c.value) !== c.value)) context.report({ node: value, messageId: 'word' })
      }
      const wanted = titleCase(whole)
      if (wanted === whole) return
      context.report({
        node, messageId: 'title', data: { wanted },
        fix: (fixer) => {
          const parts = wanted.split('\u2026')
          // A quasi's range takes in the marks around it, so the text goes where its own text is.
          return node.quasis.filter((q, i) => q.value.raw !== parts[i] && q.value.raw === q.value.cooked).map((q) => {
            const from = q.range[0] + context.sourceCode.getText(q).indexOf(q.value.raw)
            return fixer.replaceTextRange([from, from + q.value.raw.length], parts[node.quasis.indexOf(q)])
          })
        },
      })
    }
    /** The texts an expression can be: both sides of a condition. */
    const checkValue = (node, name) => {
      if (!node) return
      if (node.type === 'JSXExpressionContainer') checkValue(node.expression, name)
      else if (node.type === 'Literal' && typeof node.value === 'string') check(node, node.value)
      else if (node.type === 'TemplateLiteral' && node.expressions.length === 0) check(node, node.quasis[0].value.cooked)
      else if (node.type === 'TemplateLiteral' && BUILT_TITLES.has(name)) checkBuilt(node)
      else if (node.type === 'ConditionalExpression') { checkValue(node.consequent, name); checkValue(node.alternate, name) }
      else if (node.type === 'LogicalExpression') checkValue(node.right, name)
      else if (node.type === 'TSAsExpression') checkValue(node.expression, name)
      else if (node.type === 'ArrayExpression') node.elements.forEach((choice) => checkValue(choice, name))
    }
    const isTable = (object) => {
      let owner = object.parent
      while (owner.type === 'TSAsExpression' || owner.type === 'TSSatisfiesExpression') owner = owner.parent
      return owner.type === 'VariableDeclarator' && owner.id.type === 'Identifier' && TITLE_TABLES.test(owner.id.name)
    }
    const nameOf = (opening) => (opening.name.type === 'JSXIdentifier' ? opening.name.name : '')
    return {
      JSXAttribute(node) {
        // `title` on an HTML element is a tooltip, which may be a sentence.
        const owner = nameOf(node.parent)
        const mine = node.name.name === 'aria-label' || (/^[A-Z]/.test(owner) && !MESSAGES.test(owner))
        if (TITLE_PROPS.has(node.name.name) && mine) checkValue(node.value, node.name.name)
      },
      Property(node) {
        const key = node.key.type === 'Identifier' ? node.key.name : node.key.value
        if (!node.computed && (TITLE_KEYS.has(key) || isTable(node.parent))) checkValue(node.value, key)
      },
      VariableDeclarator(node) {
        if (node.id.type === 'Identifier' && TITLE_TABLES.test(node.id.name)) checkValue(node.init)
      },
      // Names with their values: `[['Original title', film.original_title], ['Budget', film.budget]]`.
      ArrayExpression(node) {
        const [name, value] = node.elements
        if (node.parent.type === 'ArrayExpression' && value && value.type !== 'Literal') checkValue(name)
      },
      CallExpression(node) {
        if (node.callee.type === 'Identifier' && TITLE_MAKERS.test(node.callee.name)) node.arguments.forEach((part) => checkValue(part))
      },
      JSXElement(node) {
        const isButton = /(^|[\s"'`{])btn(?=[\s"'`}]|$)/.test(classText(node.openingElement, context.sourceCode))
        if (!TITLE_TAGS.test(nameOf(node.openingElement)) && !isButton) return
        const own = (children) => children.filter((c) => !(c.type === 'JSXText' && !c.value.trim()))
        for (const child of own(node.children)) {
          const inner = child.type === 'JSXElement' && nameOf(child.openingElement) === 'span' ? own(child.children) : [child]
          // Text beside a value ("Delete {name}") is a part of a title, and only its first word is known to be the first.
          for (const part of inner) part.type === 'JSXText' ? check(part, part.value) : checkValue(part, 'title')
        }
      },
    }
  },
}

export default { rules: { 'press-on-click': pressOnClick, 'title-case': titleCaseRule, 'no-raw-timer': noRawTimer, 'label-before-icon': labelBeforeIcon, 'whole-background': wholeBackground, 'disable-reason': disableReason } }
