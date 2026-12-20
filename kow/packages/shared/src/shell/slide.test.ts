import { afterEach, describe, expect, it, vi } from 'vitest'
import type { NavigateFunction } from 'react-router'
import { animateHistory, slideTo, switchTab } from './slide'

const popped = () => new Promise<void>((resolve) => window.addEventListener('popstate', () => setTimeout(resolve, 0), { once: true }))

describe('animateHistory', () => {
  afterEach(() => { delete (document as { startViewTransition?: unknown }).startViewTransition })

  it('replays a back move between preferences and admin with a fade, not a slide', async () => {
    const seen: (string | undefined)[] = []
    const start = vi.fn((cb: () => void) => { seen.push(document.documentElement.dataset.slide); cb(); return { finished: Promise.resolve() } })
    Object.assign(document, { startViewTransition: start })
    history.pushState(null, '', '#/preferences')
    animateHistory()
    const router = vi.fn()
    window.addEventListener('popstate', router)
    history.pushState(null, '', '#/admin/dashboard')
    const done = popped()
    history.back()
    await done
    await vi.waitFor(() => expect(router).toHaveBeenCalledTimes(1))
    expect(start).not.toHaveBeenCalled()
    expect(seen).toEqual([])
    window.removeEventListener('popstate', router)
  })
})

describe('slideTo under reduced motion', () => {
  afterEach(() => { delete (document as { startViewTransition?: unknown }).startViewTransition; document.body.replaceChildren() })

  it.each(['forward', 'back', 'cross', 'fade'] as const)('%s fades the page out, then goes, then removes the fade, and nothing slides', async (direction) => {
    document.documentElement.setAttribute('data-reduced-motion', '')
    const start = vi.fn()
    Object.assign(document, { startViewTransition: start })
    document.body.innerHTML = '<div class="canvas"><main class="page"></main></div>'
    const order: string[] = []
    document.querySelector<HTMLElement>('.page')!.animate = ((frames: Keyframe) => {
      order.push(`fade ${Object.keys(frames).join()}`)
      return { finished: Promise.resolve(), cancel: () => order.push('cancel') }
    }) as unknown as Element['animate']
    await slideTo(((to: string) => { order.push(to) }) as unknown as NavigateFunction, '/admin', direction)
    // The router kept this page (the mock navigate swaps nothing): the fade is removed and the page fades back in.
    expect(order).toEqual(['fade opacity', '/admin', 'cancel', 'fade opacity'])
    expect(start).not.toHaveBeenCalled()
    expect(document.documentElement).not.toHaveAttribute('data-slide')
  })
})

describe('switchTab', () => {
  afterEach(() => { document.documentElement.removeAttribute('data-reduced-motion'); document.body.replaceChildren(); Reflect.deleteProperty(Element.prototype, 'animate') })

  it.each([[1, '32px'], [-1, '-32px']] as const)('fades the old page out, then goes, and the new page comes from side %i', async (side, from) => {
    document.body.innerHTML = '<div class="canvas"><main class="page"></main></div>'
    const order: string[] = []
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, value: (frames: Keyframe | Keyframe[]) => {
      order.push(Array.isArray(frames) ? `from ${String(frames[0]!.translate)}` : 'fade')
      return { finished: Promise.resolve(), cancel: () => {}, currentTime: 0 }
    } })
    await switchTab((() => { order.push('go') }) as unknown as NavigateFunction, '/library', side)
    expect(order).toEqual(['fade', 'go', `from ${from}`])
  })
})
