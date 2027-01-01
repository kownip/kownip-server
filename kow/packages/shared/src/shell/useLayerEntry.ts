import { useEffect, useEffectEvent, useLayoutEffect, useRef } from 'react'
import { TOUCH_QUERY } from '../layoutQueries'
import { addLayer } from './layerHistory'

/** Back closes this layer, and not the page under it (layerHistory.ts). `ModalLayer` calls it, so only a layer that is not one needs
    this. `element` is the layer's outermost element. `off` is for a layer with a route of its own. `address` is what the layer's entry
    shows in the address bar, for one that a reload opens again. */
export function useLayerEntry(element: Element | null, close: () => void, off = false, address?: string) {
  const latest = useRef(close)
  useEffect(() => { latest.current = close })
  useLayoutEffect(() => {
    if (!element || off) return
    return addLayer({ element: () => element, close: () => latest.current(), address })
  }, [element, off, address])
}

/** Back closes an open menu or popover first, on a phone and on a touch screen: there Back is a swipe or a key under the thumb, and
    the way to close what is open. With a mouse a menu gets no entry, and Back leaves the page: a press outside and Escape close it,
    menus are opened often, and each entry deletes the pages that Forward leads to. `close` is what Escape does. */
export function useMenuEntry(open: boolean, element: () => Element | null, close: () => void) {
  const find = useEffectEvent(element)
  const closed = useEffectEvent(close)
  useLayoutEffect(() => {
    if (!open || !window.matchMedia?.(TOUCH_QUERY).matches) return
    return addLayer({ element: () => find(), close: () => closed() })
  }, [open])
}
