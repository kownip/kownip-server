import { FOLLOWED } from './docs'

/** For a setting that moss keeps, and that no local key holds (`playback`, the keyboard flags). */
export const SAVED_TO_ACCOUNT = 'Saved to your account, for all your devices.'
/** For a setting that only this browser keeps. */
export const SAVED_HERE = 'Saved on this device.'

/** Says where the setting in a local key is saved. The answer comes from the list that decides it (`FOLLOWED`), so the text cannot say
    something else. */
export const savedText = (local: { readonly key: string }) =>
  FOLLOWED.some((doc) => doc.locals.some((l) => l.key === local.key)) ? SAVED_TO_ACCOUNT : SAVED_HERE
