// Development-only response delay for the real moss server. Never buffers media streams.
import http from 'node:http'

const target = new URL(process.env.SLOW_PROXY_TARGET ?? 'http://127.0.0.1:8080')
const delay = Number(process.argv[2] ?? 1500)
const port = Number(process.argv[3] ?? 19081)
if (!Number.isFinite(delay) || delay < 0) throw new Error('delay must be a non-negative number')

http.createServer((req, res) => {
  const upstream = http.request({ hostname: target.hostname, port: target.port, method: req.method, path: req.url, headers: { ...req.headers, host: target.host } }, (response) => {
    // Pause the upstream until the delay expires, then stream it without buffering.
    response.pause()
    const timer = setTimeout(() => {
      if (res.destroyed) return response.destroy()
      res.writeHead(response.statusCode ?? 502, response.headers)
      response.pipe(res)
      response.resume()
    }, delay)
    res.on('close', () => { clearTimeout(timer); response.destroy() })
    response.on('error', () => res.destroy())
  })
  upstream.on('error', (err) => {
    if (!res.headersSent && !res.destroyed) { res.writeHead(502); res.end('Upstream unavailable') }
    else res.destroy(err)
  })
  req.on('aborted', () => upstream.destroy())
  req.pipe(upstream)
}).listen(port, '127.0.0.1', () => console.log(`delaying responses by ${delay}ms; proxying to ${target.origin}`))
