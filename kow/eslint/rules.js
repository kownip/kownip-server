// The rules of KOW that a person would else have to remember. Each message says what to do instead. A correction that comes up
// twice in a review becomes a rule here (or a test next to the code, for CSS), not a line in a document.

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

export default { rules: { 'no-raw-timer': noRawTimer, 'label-before-icon': labelBeforeIcon, 'whole-background': wholeBackground, 'disable-reason': disableReason } }
