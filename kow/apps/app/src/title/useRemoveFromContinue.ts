// Taking a title off Continue watching, with the toast that says so. Its places and watched marks stay.
import { useToast } from '@kow/shared'
import { useSetOnContinue, type OnContinue } from '../queries/continueWatching'

export function useRemoveFromContinue() {
  const { mutateAsync } = useSetOnContinue()
  const toast = useToast()
  // A refused change has its own toast (`useSetOnContinue`).
  const ignore = () => undefined
  return (item: OnContinue) =>
    void mutateAsync({ ...item, on: false }).then(() => toast(`${item.title} is not in Continue watching now.`, { action: { label: 'Undo', onClick: () => void mutateAsync({ ...item, on: true }).catch(ignore) } }), ignore)
}
