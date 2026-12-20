/** Calls `step` before each paint with the time (ms) and the seconds since the last one, until `step` returns false or the
    returned function is called. For a thing that follows a finger; a thing that only goes to a place uses `glide`. */
export function everyFrame(step: (now: number, seconds: number) => boolean): () => void {
  let last = performance.now()
  let id = requestAnimationFrame(function frame(now) {
    const seconds = Math.min(0.032, Math.max(0, (now - last) / 1000))
    last = now
    if (step(now, seconds)) id = requestAnimationFrame(frame)
  })
  return () => cancelAnimationFrame(id)
}
