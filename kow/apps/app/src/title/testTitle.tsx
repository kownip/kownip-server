import { useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import type { LoadedTitle } from '../queries/titleCalls'
import { titleQuery } from '../queries/titles'
import { TitleDetail } from './TitleDetail'
import { useTitle } from './page/useTitle'

/* Test-only. */

/** The page of a title that a library holds, with moss's answer for it in place already. */
export function LibraryTitle({ title }: { title: LoadedTitle }) {
  const client = useQueryClient()
  const id = title.kind === 'movie' ? title.movie.id : title.series.id
  useState(() => client.setQueryData(titleQuery(id).queryKey, title))
  return <TitleDetail title={useTitle({ id, discovery: false })} />
}
