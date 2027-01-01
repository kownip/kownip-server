/* What kownip's background work is called on a page. moss names a job and a task by a code (`segments.extract`) and says
   what it works on (`subject`); the words around that are here, so no page shows a code. */
import type { Job, Queue } from '../api/queries/jobs'

export type QueueTask = Queue['next'][number]

/** A kind of work in words: `now` while it runs ("Scanning Anime"), `next` while it waits ("Scan Anime"). `of` follows
    both when the subject is not known; without it the words need no subject. */
interface Words {
  now: string
  next: string
  of?: string
  /** What follows the subject ("Read Dune (2021) again"). */
  after?: string
  /** What it does, for the line under its title. */
  about?: string
  /** The title while it runs, for work whose subject goes on the line under it. */
  title?: string
}

/** Every kind of job. */
const JOB_WORDS: Record<Job['kind'], Words> = {
  scan: { now: 'Scanning', next: 'Scan', of: 'a library' },
  metadata: { now: 'Getting posters and details for', next: 'Posters and details for', of: 'changed titles' },
  reindex: { now: 'Rebuilding the search index', next: 'Rebuild the search index' },
  'title-search': { now: 'Searching for', next: 'Search for', of: 'a title', about: 'Asking every indexer' },
  'title-move': { now: 'Moving the files of', next: 'Move the files of', of: 'a title' },
  'request-search': { now: 'Searching for', next: 'Search for', of: 'a request', about: 'Asking every indexer' },
  'wanted-missing': { now: 'Searching for missing titles', next: 'Search for missing titles' },
  'wanted-cutoff': { now: 'Searching for better files', next: 'Search for better files' },
  'rss-sync': { now: 'Reading new releases', next: 'Read new releases', about: 'From every indexer' },
  'usenet-health': { now: 'Checking files on Usenet', next: 'Check files on Usenet', about: 'Are all parts still there' },
  'download-client-redownload': { now: 'Replacing the files of a removed download client', next: 'Replace the files of a removed download client' },
  export_strm: { now: 'Writing the .strm files', next: 'Write the .strm files' },
  segments: { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a library' },
  'segments.now': { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a title' },
  'segments.community': { now: 'Getting intro and credits times', next: 'Get intro and credits times', about: 'From the community databases' },
  'tasks.prune': { now: 'Cleaning up old job history', next: 'Clean up old job history' },
  'metadata.sweep': { now: 'Cleaning up unused title details', next: 'Clean up unused title details' },
  'logs.purge': { now: 'Cleaning up old logs', next: 'Clean up old logs' },
  'db.backup': { now: 'Saving a copy of the database', next: 'Save a copy of the database' },
  'usenet.layouts': { now: 'Checking the Usenet post lists', next: 'Check the Usenet post lists' },
  'downloads.refresh': { now: 'Checking the download clients', next: 'Check the download clients', about: 'For finished downloads' },
  'downloads.held': { now: 'Checking the releases that wait', next: 'Check the releases that wait', about: 'Is the delay over' },
  'requests.sweep': { now: 'Searching for open requests', next: 'Search for open requests' },
  reread: { now: 'Reading', next: 'Read', of: 'the details of files', after: 'again' },
  discover: { now: 'Making the Discover page of', next: 'Make the Discover page of', of: 'a user', about: 'From what they watched' },
}

/** The tasks that say more than their job does. The single task of a job (`rss-sync.run`) takes the job's words. */
const TASK_WORDS: Record<string, Words> = {
  'scan.walk': { now: 'Scanning', next: 'Scan', of: 'a library', about: 'Looking for new and changed files' },
  probe: { now: 'Reading', next: 'Read', of: 'a file', about: 'Its video, audio and subtitles' },
  reread: { now: 'Reading', next: 'Read', of: 'a file', after: 'again', about: 'For details that an older version did not read' },
  'metadata.movie': { now: 'Getting the poster for', next: 'Poster for', of: 'a movie' },
  'metadata.series': { now: 'Getting the poster for', next: 'Poster for', of: 'a series' },
  'metadata.movie_details': { now: 'Getting details for', next: 'Details for', of: 'a movie', about: 'Cast and artwork' },
  'metadata.series_details': { now: 'Getting details for', next: 'Details for', of: 'a series', about: 'Cast, seasons and episodes' },
  'metadata.title_art': { now: 'Getting artwork for', next: 'Artwork for', of: 'a title' },
  'metadata.changes': { now: 'Looking for changed titles', next: 'Look for changed titles' },
  'search.reindex': JOB_WORDS.reindex,
  'segments.plan': { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a library', about: 'Choosing the files to check' },
  'segments.plan_now': { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a title', about: 'Choosing the files to check' },
  'segments.extract': { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a file', about: 'Reading the file' },
  'segments.extract_now': { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a file', about: 'Reading the file' },
  'segments.compare': { now: 'Finding intros and credits in', next: 'Find intros and credits in', of: 'a season', about: 'Comparing its episodes' },
  'segments.compare_movie': { now: 'Finding the credits of', next: 'Find the credits of', of: 'a movie' },
  'segments.introdb_sync': JOB_WORDS['segments.community'],
  'segments.lookup': { now: 'Getting intro and credits times for', next: 'Intro and credits times for', of: 'a title', about: 'From the community databases' },
  'usenet-health.check': { now: 'Checking', next: 'Check', of: 'a new download', about: 'are all parts still on Usenet', title: 'Checking a new download' },
}

const say = (words: Words, form: 'now' | 'next', subject?: string) =>
  words.of === undefined ? words[form] : [words[form], subject ?? words.of, words.after].filter(Boolean).join(' ')

const jobWords = (kind: string): Words | undefined => (JOB_WORDS as Record<string, Words>)[kind]
const taskWords = (kind: string): Words | undefined => TASK_WORDS[kind] ?? jobWords(kind.replace(/\.run$/, ''))

/** The words for work that a newer moss names and this page does not know. */
const UNKNOWN = 'Background work'

/** A kind of task without its subject: "Read a file". For a log line, which names the kind only. */
export function taskKindName(kind: string): string {
  const words = taskWords(kind)
  return words ? say(words, 'next') : UNKNOWN
}

/** A waiting task: "Scan Movies", "Details for Andor". */
export function waitingTitle(task: QueueTask): string {
  const words = taskWords(task.kind) ?? (task.job && jobWords(task.job.kind))
  return words ? say(words, 'next', task.subject) : task.subject ?? UNKNOWN
}

/** A running task: its title, and the line under it. */
export function runningWords(task: QueueTask): { title: string; about?: string } {
  const words = taskWords(task.kind) ?? (task.job && jobWords(task.job.kind))
  if (!words) return { title: task.subject ?? UNKNOWN }
  if (words.title) return { title: words.title, about: [task.subject, words.about].filter(Boolean).join(' · ') }
  return { title: say(words, 'now', task.subject), about: words.about }
}

/** A running job with many tasks, named as a whole: "Scanning Anime". Undefined for a kind without words. */
export function runningJobTitle(job: NonNullable<QueueTask['job']>): string | undefined {
  const words = jobWords(job.kind)
  return words && say(words, 'now', job.subject)
}
