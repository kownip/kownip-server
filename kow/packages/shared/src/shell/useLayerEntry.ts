import { useEffect, useLayoutEffect, useRef } from 'react'
import { addLayer } from './layerHistory'

/** Back closes this layer, and not the page under it (layerHistory.ts). `ModalLayer` calls it, so only a layer that is not one needs
    this. `element` is the layer's outermost element. `off` is for a layer with an address of its own. */
export function useLayerEntry(element: Element | null, close: () => void, off = false) {
  const latest = useRef(close)
  useEffect(() => { latest.current = close })
  useLayoutEffect(() => {
    if (!element || off) return
    return addLayer({ element: () => element, close: () => latest.current() })
  }, [element, off])
}
