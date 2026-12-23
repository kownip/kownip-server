import '../../watch-party/PlayerWatchParty.css' // the prompt sheet (`pl-prompt`)

/** Shown when the player cannot show a PGS track of a 4K video. The other way to show it is to convert the video in 4K, which can
    slow down the whole server, so the person chooses it. */
export function BurnInPrompt({ onConvert, onClose }: { onConvert: () => void; onClose: () => void }) {
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="Subtitles">
      <p>The player cannot show these subtitles. The server can convert the 4K video to include them. Playback can become slow.</p>
      <div className="pl-prompt-row">
        <button type="button" className="btn" onClick={onClose}>Not now</button>
        <button type="button" className="btn" onClick={onConvert}>Convert the video</button>
      </div>
    </div>
  )
}
