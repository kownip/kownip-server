import { isWebKit } from '../engine'
import { CEIL, LIMIT } from '../scrim'
import { blurHeight, canvasScale, sizeOf, type Box, type Pane } from './geometry'
import { REFERENCE, type GlassParams } from './settings'
import { BLUR_FRAGMENT, FULL_VERTEX, PANE_FRAGMENT, PANE_VERTEX, PICTURE_FRAGMENT } from './shaders'

/** What one drawing shows. Places are in CSS pixels of a player of `w` x `h`. */
export interface Scene {
  w: number; h: number; dpr: number
  /** Where the picture lies, without its black bars. */
  picture: Box
  /** The opacity of the picture: it fades in after the loading screen. */
  seen: number
  /** The dark fades at the top and the bottom, as in PlayerHost.css. */
  fades: { height: number; top: number; bottom: number } | null
  panes: Pane[]
  params: GlassParams
}
export interface Picture { image: CanvasImageSource; w: number; h: number }

/** The browser gives no usable WebGL, or it stopped giving one. */
export class NoWebGL extends Error {}
/** The browser does not let the page read this picture (another site's, or a protected one). */
export class PictureRefused extends Error {}
/** The picture is see-through: the browser has no frame of the video yet (WebKit, before it plays), or it copies nothing and says
    nothing. */
export class PictureEmpty extends Error {}

const FLOATS = 5 // x y w h alpha
const MARGIN = 26 // CSS pixels around a pane for its shadow, at the reference size

/** Draws every glass button of one player in one WebGL2 context. The picture goes to the GPU once for a frame and is blurred once, small;
    each button then reads that. */
export class GlassRenderer {
  private readonly gl: WebGL2RenderingContext
  private readonly small: OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D
  private readonly programs
  private readonly source: WebGLTexture
  private readonly targets: { texture: WebGLTexture; frame: WebGLFramebuffer }[]
  private readonly panes: WebGLBuffer
  private targetSize = ''
  private proven = false
  private filled = false
  /** The rows of the picture that the blur reads. */
  private rows = 0
  /** WebKit gives a video straight to WebGL (`take`). */
  private readonly straight = isWebKit()
  private timers: { query: WebGLQuery; ext: { TIME_ELAPSED_EXT: number } }[] = []

  constructor(private readonly canvas: HTMLCanvasElement) {
    // `failIfMajorPerformanceCaveat`: a browser that would draw this on the CPU says no here.
    const gl = canvas.getContext('webgl2', { alpha: true, antialias: false, depth: false, stencil: false, failIfMajorPerformanceCaveat: true })
    const small = document.createElement('canvas').getContext('2d')
    if (!gl || gl.isContextLost() || !small) throw new NoWebGL('no WebGL2')
    this.gl = gl
    this.small = small
    this.programs = {
      picture: this.program(FULL_VERTEX, PICTURE_FRAGMENT, ['source', 'picture', 'fades', 'seen', 'stepX']),
      blur: this.program(FULL_VERTEX, BLUR_FRAGMENT, ['source', 'stepY']),
      pane: this.program(PANE_VERTEX, PANE_FRAGMENT, ['size', 'margin', 'behind', 'pictureSize', 'unit', 'pixel', 'tint', 'bend', 'light', 'shadow', 'scrim', 'shadows']),
    }
    this.source = this.texture()
    this.targets = [0, 1].map(() => ({ texture: this.texture(), frame: gl.createFramebuffer()! }))
    this.panes = gl.createBuffer()!
    gl.bindBuffer(gl.ARRAY_BUFFER, this.panes)
    for (const [at, size, offset] of [[0, 4, 0], [1, 1, 16]] as const) {
      gl.enableVertexAttribArray(at)
      gl.vertexAttribPointer(at, size, gl.FLOAT, false, FLOATS * 4, offset)
      gl.vertexAttribDivisor(at, 1)
    }
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
  }

  private program<const N extends string>(vertex: string, fragment: string, names: readonly N[]) {
    const { gl } = this
    const program = gl.createProgram()
    for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]] as const) {
      const shader = gl.createShader(type)!
      gl.shaderSource(shader, text)
      gl.compileShader(shader)
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new NoWebGL(gl.getShaderInfoLog(shader) ?? 'a shader did not compile')
      gl.attachShader(program, shader)
      gl.deleteShader(shader)
    }
    gl.linkProgram(program)
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new NoWebGL(gl.getProgramInfoLog(program) ?? 'a program did not link')
    return { program, at: Object.fromEntries(names.map((name) => [name, gl.getUniformLocation(program, name)])) as Record<N, WebGLUniformLocation | null> }
  }

  private texture(): WebGLTexture {
    const { gl } = this
    const texture = gl.createTexture()
    gl.bindTexture(gl.TEXTURE_2D, texture)
    for (const [name, value] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]] as const) gl.texParameteri(gl.TEXTURE_2D, name, value)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 0, 0, 255]))
    return texture
  }

  /** Takes the frame that the picture shows now. Throws PictureRefused when the page may not read it, and PictureEmpty when it got
      nothing. */
  take({ image, w, h }: Picture, sigma: number, pictureHeight: number): void {
    const { gl, small } = this
    const height = blurHeight(pictureHeight, sigma, h), width = Math.max(1, Math.round((height * w) / h))
    this.rows = height
    gl.bindTexture(gl.TEXTURE_2D, this.source)
    try {
      const video = this.straight && image instanceof HTMLVideoElement ? image : undefined
      if (!(video && this.takeStraight(video, w, h))) {
        if (small.canvas.width !== width || small.canvas.height !== height) {
          small.canvas.width = width
          small.canvas.height = height
          small.imageSmoothingQuality = 'medium' // a 4K frame made small in one step of `low` would flicker
          small.globalCompositeOperation = 'copy'
        }
        // Through a 2D canvas, and not straight from the video: that way Chrome maps an HDR video to the colours it shows. The
        // direct way gives grey, washed out ones.
        small.drawImage(image, 0, 0, width, height)
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, small.canvas as HTMLCanvasElement)
        if (!this.proven && this.empty(width, height)) throw new PictureEmpty('the browser gave an empty picture')
        this.proven = !video // this proves nothing for the direct way, which is tried again with the next frame
      }
    } catch (e) {
      if (e instanceof PictureEmpty) throw e
      throw new PictureRefused(String(e))
    }
    this.filled = true
  }

  /** WebKit takes 10 to 28 ms to read a 2D canvas into WebGL, which is too slow for each frame, and 1 to 5 ms for the video itself
      (iOS 27, 1080p to 4K). The colours are right that way too, also of HDR. The mipmaps make the frame small. False: the video
      has no frame for WebGL yet, as before it plays. */
  private takeStraight(video: HTMLVideoElement, w: number, h: number): boolean {
    const { gl } = this
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, video)
    if (!this.proven && this.empty(w, h)) return false
    this.proven = true
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR)
    gl.generateMipmap(gl.TEXTURE_2D)
    return true
  }

  /** A frame of a video has no see-through pixel, so one proves that nothing was copied. */
  private empty(width: number, height: number): boolean {
    const { gl } = this
    if (gl.isContextLost()) return false
    const pixel = new Uint8Array(4)
    const frame = gl.createFramebuffer()
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame)
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.source, 0)
    gl.readPixels(width >> 1, height >> 1, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel)
    gl.deleteFramebuffer(frame)
    return pixel[3] === 0
  }

  /** The next picture is another video's: forget this one, and check the next one again. */
  forget(): void {
    this.proven = this.filled = false
  }

  draw({ w, h, dpr, picture, seen, fades, panes, params }: Scene): void {
    const { gl, canvas, programs, targets } = this
    const scale = canvasScale(w, h, dpr)
    const width = Math.max(1, Math.round(w * scale)), height = Math.max(1, Math.round(h * scale))
    if (canvas.width !== width) canvas.width = width
    if (canvas.height !== height) canvas.height = height

    const size = sizeOf(picture), sigma = params.sigma * size
    // Texels of the blur are as large as those of the picture, over the whole player.
    const rows = blurHeight(picture.h, sigma, this.filled ? this.rows : 0) / picture.h
    const bw = Math.max(1, Math.min(2048, Math.round(w * rows))), bh = Math.max(1, Math.min(2048, Math.round(h * rows)))
    if (this.targetSize !== `${bw}x${bh}`) {
      this.targetSize = `${bw}x${bh}`
      for (const { texture, frame } of targets) {
        gl.bindTexture(gl.TEXTURE_2D, texture)
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, bw, bh, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
        gl.bindFramebuffer(gl.FRAMEBUFFER, frame)
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0)
      }
    }

    gl.disable(gl.BLEND)
    gl.viewport(0, 0, bw, bh)
    gl.bindFramebuffer(gl.FRAMEBUFFER, targets[0]!.frame)
    gl.useProgram(programs.picture.program)
    const p = programs.picture.at
    gl.uniform4f(p.picture, picture.x / w, picture.y / h, picture.w / w, picture.h / h)
    gl.uniform3f(p.fades, fades?.height ?? 0, fades?.top ?? 0, fades?.bottom ?? 0)
    gl.uniform1f(p.seen, this.filled ? seen : 0)
    gl.uniform1f(p.stepX, sigma / 2 / w)
    gl.bindTexture(gl.TEXTURE_2D, this.source)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
    gl.bindFramebuffer(gl.FRAMEBUFFER, targets[1]!.frame)
    gl.useProgram(programs.blur.program)
    gl.uniform1f(programs.blur.at.stepY, sigma / 2 / h)
    gl.bindTexture(gl.TEXTURE_2D, targets[0]!.texture)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)

    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
    gl.viewport(0, 0, width, height)
    gl.clearColor(0, 0, 0, 0)
    gl.clear(gl.COLOR_BUFFER_BIT)
    gl.enable(gl.BLEND)
    gl.useProgram(programs.pane.program)
    const g = programs.pane.at
    // A small player has small buttons too, so its edges stay almost as thick.
    const unit = Math.min(2.5, Math.max(0.75, size / REFERENCE))
    gl.uniform2f(g.size, w, h)
    gl.uniform1f(g.pictureSize, size)
    gl.uniform1f(g.unit, unit)
    gl.uniform1f(g.pixel, 1 / scale)
    gl.uniform1f(g.margin, MARGIN * unit)
    gl.uniform1f(g.tint, params.tint)
    gl.uniform1f(g.bend, params.bend)
    gl.uniform1f(g.light, params.light)
    gl.uniform1f(g.shadow, params.shadow)
    gl.uniform3f(g.scrim, LIMIT, CEIL, params.cover)
    gl.bindTexture(gl.TEXTURE_2D, targets[1]!.texture)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(panes.flatMap(({ x, y, w: pw, h: ph, alpha }) => [x, y, pw, ph, alpha])), gl.DYNAMIC_DRAW)
    // All the shadows first, so that none falls on the next button.
    for (const shadows of params.shadow > 0 ? [1, 0] : [0]) {
      gl.uniform1i(g.shadows, shadows)
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, panes.length)
    }
  }

  /** Times what `work` gives the GPU, where the browser can tell. Returns the times of earlier work that are known now, in ms. */
  timed(work: () => void): number[] {
    const { gl, timers } = this
    const ext = gl.getExtension('EXT_disjoint_timer_query_webgl2') as { TIME_ELAPSED_EXT: number } | null
    const query = ext && timers.length < 4 ? gl.createQuery() : null
    if (ext && query) gl.beginQuery(ext.TIME_ELAPSED_EXT, query)
    try { work() } finally {
      if (ext && query) { gl.endQuery(ext.TIME_ELAPSED_EXT); timers.push({ query, ext }) }
    }
    const known: number[] = []
    while (timers[0] && gl.getQueryParameter(timers[0].query, gl.QUERY_RESULT_AVAILABLE)) {
      const { query: done } = timers.shift()!
      known.push(Number(gl.getQueryParameter(done, gl.QUERY_RESULT)) / 1e6)
      gl.deleteQuery(done)
    }
    return known
  }

  /** Gives the context back at once: a page may only hold a few. */
  dispose(): void {
    this.gl.getExtension('WEBGL_lose_context')?.loseContext()
  }
}
