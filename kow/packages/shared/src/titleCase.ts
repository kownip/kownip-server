const SMALL = new Set(['a', 'an', 'and', 'at', 'for', 'in', 'of', 'on', 'or', 'per', 'the', 'to'])
/** Names that start with a small letter, and "moss", which is how the server's own files and logs are called. */
const NAMES = new Set(['kownip', 'moss', 'qbittorrent', 'rtorrent', 'nzbdav', 'ffmpeg'])

/** Title case: every word starts with a capital except short joining words. A word that has a capital inside it ("iPhone",
    "qBittorrent"), starts with something else than a small letter ("(ms)", "4K") or is a name with a small letter ("kownip") is left
    alone. The apps and the server have the same rule. Only for kownip's own words: a name that a person gave never changes. The lint
    rule `kow/title-case` uses it, so a title is written this way in the source and needs no call. */
export function titleCase(text: string): string {
  return text.split(' ').map((w, i) => {
    const bare = w.replace(/\W+$/, '')
    const stays = !/^[a-z]/.test(w) || (i > 0 && SMALL.has(w)) || NAMES.has(bare.replace(/'s$/, '')) || /[A-Z]|[./_]\w/.test(w)
    return stays ? w : w.charAt(0).toUpperCase() + w.slice(1)
  }).join(' ')
}
