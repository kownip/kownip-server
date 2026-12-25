import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useErrorToast } from '@kow/shared'
import { putBack, without, type Items } from './lists'
import { putBackOnContinue, removeFromContinue, type ContinueItem } from './titleCalls'
import { continueKeys } from './titles'

/** A title on Continue watching. `itemId`: the movie, or the episode on its card, which stands for its whole series. */
export interface OnContinue { itemId: string; title: string }

/** The entry of Continue watching that stands for a title: the movie, or an episode of the series. */
export const continueEntryOf = (list: Items<ContinueItem> | undefined, t: { kind: 'movie' | 'series'; id: string }) =>
  list?.items.find((i) => (t.kind === 'movie' ? i.kind === 'movie' && i.item_id === t.id : i.series_id === t.id))

/** Takes a title off Continue watching, or puts it back (`on`). A title that is taken off leaves every list at once. When moss refuses, it
    comes back and a toast says so. */
export function useSetOnContinue() {
  const client = useQueryClient()
  const errorToast = useErrorToast()
  return useMutation({
    mutationKey: continueKeys.all,
    mutationFn: ({ itemId, on }: OnContinue & { on: boolean }) => (on ? putBackOnContinue : removeFromContinue)(itemId),
    onMutate: async ({ itemId, on }) => {
      if (on) return undefined
      // An answer that was on its way holds the list from before this change.
      await client.cancelQueries({ queryKey: continueKeys.all })
      const before = client.getQueriesData<Items<ContinueItem>>({ queryKey: continueKeys.all })
      client.setQueriesData<Items<ContinueItem>>({ queryKey: continueKeys.all }, (list) => without(list, (i) => i.item_id === itemId))
      return before
    },
    onError: (error, { itemId, title, on }, before) => {
      before?.forEach(([key, list]) => client.setQueryData<Items<ContinueItem>>(key, (now) => putBack(now, list, (i) => i.item_id === itemId)))
      errorToast(error, on ? `Couldn't put ${title} back` : `Couldn't remove ${title} from Continue watching`)
    },
    // The last of several changes reads the lists again: an answer between two would undo the second one on screen.
    onSettled: () => { if (client.isMutating({ mutationKey: continueKeys.all }) === 1) void client.invalidateQueries({ queryKey: continueKeys.all }) },
  })
}
