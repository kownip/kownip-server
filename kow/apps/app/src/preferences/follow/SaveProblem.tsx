import { useSaveFailed } from './failedSaves'
import './SaveProblem.css'

/** Says that the last change of a setting was not saved, and that the setting is back where it was. For an exact document
    (`docs.ts`); without `fields`, for every setting in it. */
export function SaveProblem({ doc, fields }: { doc: string; fields?: string[] }) {
  return useSaveFailed(doc, fields) && <p className="pf-problem" role="alert">Couldn’t save that change. The setting is back to what it was. Try again.</p>
}
