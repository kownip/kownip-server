import { largest, SKETCH_WIDTH, tone, type Light } from './script'

/** The picture ends where the light does, at this many radii. */
export const REACH = Math.sqrt(6)
const SIDE = 128

// From the glass to the three fields of the backdrop.
const WAYS = [[-0.5, -0.78], [0.4, 0.13], [-0.24, 1.02]].map(([x = 0, y = 0]) => [x / Math.hypot(x, y), y / Math.hypot(x, y)] as const)

/** How wide the picture of a light is when the light is largest, in units. */
export const pictureWidth = (light: Light) => 2 * REACH * largest(light) * SKETCH_WIDTH

/** Draws the puff of light at the hit once, and the animation only makes the picture larger: in the middle the three colours of the
    scheme are mixed, and each leans toward the place where its light stays. `colors` are red, green and blue, 0 to 255. */
export function drawPuff(canvas: HTMLCanvasElement, light: Light, colors: readonly (readonly number[])[]): void {
  const context = canvas.getContext('2d')
  if (!context) return
  canvas.width = canvas.height = SIDE
  const image = context.createImageData(SIDE, SIDE)
  const lights = colors.map((color) => {
    const linear = color.map((part) => (part / 255) ** 2.2)
    return linear.map((part) => part / Math.max(...linear))
  })
  const mixed = [0, 0, 0]
  for (let i = 0; i < SIDE * SIDE; i++) {
    const right = (((i % SIDE) + 0.5) / SIDE) * 2 - 1
    const down = ((Math.floor(i / SIDE) + 0.5) / SIDE) * 2 - 1
    const away = Math.hypot(right, down) * REACH
    if (away >= REACH) continue
    const ball = (1 - (away * away) / 6) ** 3 / (1 + 2.6 * away * away)
    let sum = 0
    mixed.fill(0)
    for (let n = 0; n < 3; n++) {
      const weight = Math.exp((1.5 * (right * WAYS[n]![0] + down * WAYS[n]![1]) * REACH * light.lean) / (away * light.lean + 0.22))
      sum += weight
      for (let part = 0; part < 3; part++) mixed[part]! += lights[n]![part]! * weight
    }
    const brightness = (mixed[0]! * 0.2126 + mixed[1]! * 0.7152 + mixed[2]! * 0.0722) / sum
    const shown = mixed.map((part) => tone(((part / sum) * 0.8 * light.peak * ball) / Math.max(brightness, 0.3)))
    const strongest = Math.max(...shown)
    shown.forEach((part, n) => { image.data[i * 4 + n] = (part / strongest) * 255 })
    image.data[i * 4 + 3] = strongest * 255
  }
  context.putImageData(image, 0, 0)
}
