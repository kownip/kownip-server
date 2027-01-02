import { localStorageTablePrefs } from '../../components/tablePrefs'
import { ADMIN_TABLES } from '../../storageKeys'

/** The rows a list of this page starts with, before Show More. */
export const FIRST_ROWS = 10

export const QUEUE_TABLE = localStorageTablePrefs(ADMIN_TABLES.downloadQueue)

export const HELD_TABLE = localStorageTablePrefs(ADMIN_TABLES.heldReleases)

export const HISTORY_TABLE= localStorageTablePrefs(ADMIN_TABLES.downloadHistory)

export const BLOCKED_TABLE = localStorageTablePrefs(ADMIN_TABLES.acquisitionBlocklist)

export const DOWNLOADER_TABLE = localStorageTablePrefs(ADMIN_TABLES.downloaderQueue)

export const DOWNLOADER_TORRENTS_TABLE = localStorageTablePrefs(ADMIN_TABLES.downloaderTorrents)

export const DOWNLOADER_STREAMS_TABLE = localStorageTablePrefs(ADMIN_TABLES.downloaderStreams)
