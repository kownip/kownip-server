import { useEffect } from 'react'
import { useSearchParams } from 'react-router'

/** `?page=` as a page number from 1. Anything else is page 1. */
export function parsePage(value: string | null): number {
  const n = Number(value)
  return Number.isInteger(n) && n >= 1 ? n : 1
}

/** The page of a list, and how many rows a page has, in the address (`?page=3&size=50`), so that Back, a reload and a
    shared link show the same rows. The first page and the first size of `sizes` leave no parameter. Another size starts
    again at page 1. A page that narrows its list with other parameters removes `page` when it changes one of them. */
export function usePageParams<Size extends number | 'all'>(sizes: readonly Size[]) {
  const [params, setParams] = useSearchParams()
  const page = parsePage(params.get('page'))
  const size = sizes.find((s) => String(s) === params.get('size')) ?? sizes[0]!
  const set = (change: (next: URLSearchParams) => void) => setParams((now) => {
    const next = new URLSearchParams(now)
    change(next)
    return next
  }, { replace: true })
  const setPage = (n: number) => set((p) => { if (n <= 1) p.delete('page'); else p.set('page', String(n)) })
  const setSize = (s: Size) => set((p) => { p.delete('page'); if (s === sizes[0]) p.delete('size'); else p.set('size', String(s)) })
  return { page, size, setPage, setSize }
}

/** A page after the end (rows were removed, or an old link) goes to the last one. `pages` is undefined until the list has
    arrived: before that, no page is too far. */
export function useLastPage(page: number, pages: number | undefined, setPage: (page: number) => void) {
  const beyond = pages !== undefined && page > pages
  useEffect(() => {
    if (beyond) setPage(pages)
  }, [beyond, pages, setPage])
}
