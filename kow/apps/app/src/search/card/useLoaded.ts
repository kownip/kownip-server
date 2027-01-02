import { useEffect, useState } from 'react'

/** The address once its picture has loaded, and whether it is done: loaded, failed, or there is none. */
export function useLoaded(src: string | undefined): { src?: string; done: boolean } {
  const [loaded, setLoaded] = useState<string>()
  const [finished, setFinished] = useState<string>()
  useEffect(() => {
    if (!src) return
    const img = new Image()
    img.onload = () => { setLoaded(src); setFinished(src) }
    img.onerror = () => setFinished(src)
    img.src = src
    return () => { img.onload = null; img.onerror = null }
  }, [src])
  return { src: src && loaded === src ? src : undefined, done: !src || finished === src }
}
