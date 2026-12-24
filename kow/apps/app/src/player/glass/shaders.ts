/* The maths of the bending (the shape distance, the edge, rim, base, corner and ripple terms, and the tint) comes from
   liquid-glass-js by Armagan Amcalar (https://github.com/dashersw/liquid-glass-js, container.js), MIT: see
   LICENSES/liquid-glass-js-MIT.txt. The rest is ours: one blur for all buttons, the light, the shadow and the scrim. */

/** A strip that covers the whole target. The first row of every picture here is the top one. */
export const FULL_VERTEX = `#version 300 es
out vec2 uv;
void main() {
  uv = vec2(gl_VertexID & 1, gl_VertexID >> 1);
  gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}`

/** The player as it is behind the buttons: the picture in its black bars, under the dark fades at the top and the bottom.
    This pass also blurs it sideways. */
export const PICTURE_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D source;
uniform vec4 picture;   // where the picture lies in the player, as shares: x y w h
uniform vec3 fades;     // the height of the fades, the darkness of the top one and of the bottom one
uniform float seen;     // the opacity of the video
uniform float stepX;    // half a sigma, as a share of the player's width
in vec2 uv;
out vec4 color;
vec3 player(vec2 at) {
  vec2 p = (at - picture.xy) / picture.zw;
  vec2 inside = step(vec2(0.0), p) * step(p, vec2(1.0));
  return texture(source, p).rgb * inside.x * inside.y * seen;
}
void main() {
  vec3 sum = vec3(0.0);
  float total = 0.0;
  for (float i = -6.0; i <= 6.0; i += 1.0) {
    float weight = exp(-i * i / 8.0);
    sum += player(vec2(uv.x + i * stepX, uv.y)) * weight;
    total += weight;
  }
  float dark = 0.0;
  if (fades.x > 0.0) dark = max(max(0.0, 1.0 - uv.y / fades.x) * fades.y, max(0.0, 1.0 - (1.0 - uv.y) / fades.x) * fades.z);
  color = vec4(sum / total * (1.0 - dark), 1.0);
}`

export const BLUR_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D source;
uniform float stepY;
in vec2 uv;
out vec4 color;
void main() {
  vec3 sum = vec3(0.0);
  float total = 0.0;
  for (float i = -6.0; i <= 6.0; i += 1.0) {
    float weight = exp(-i * i / 8.0);
    sum += texture(source, vec2(uv.x, uv.y + i * stepY)).rgb * weight;
    total += weight;
  }
  color = vec4(sum / total, 1.0);
}`

/** One capsule for each button. The corners reach past it, for the shadow. */
export const PANE_VERTEX = `#version 300 es
layout(location = 0) in vec4 box;    // CSS pixels: x y w h
layout(location = 1) in float alpha;
uniform vec2 size;      // the player, in CSS pixels
uniform float margin;
uniform sampler2D behind;
out vec2 at;            // from the middle of the pane, in CSS pixels
flat out vec2 middle;
flat out vec2 halfSize;
flat out float fade;
flat out vec3 mean;     // the mean colour behind the icon
void main() {
  vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0 - 1.0;
  halfSize = box.zw * 0.5;
  middle = box.xy + halfSize;
  at = corner * (halfSize + margin);
  fade = alpha;
  mean = vec3(0.0);
  for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++)
    mean += textureLod(behind, (middle + vec2(x, y) * 0.36 * halfSize) / size, 0.0).rgb;
  mean /= 25.0;
  vec2 place = (middle + at) / size;
  gl_Position = vec4(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 0.0, 1.0);
}`

export const PANE_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D behind;
uniform vec2 size;
uniform float pictureSize;  // CSS pixels
uniform float unit;         // CSS pixels for each pixel of the library's reference player
uniform float pixel;        // CSS pixels in one canvas pixel
uniform float tint;
uniform float bend;
uniform float light;
uniform float shadow;
uniform vec3 scrim;         // the luminance limit, the most black, the share of it to lay
uniform bool shadows;       // draw the shadows, or the panes
in vec2 at;
flat in vec2 middle;
flat in vec2 halfSize;
flat in float fade;
flat in vec3 mean;
out vec4 color;

float luminance(vec3 c) { return dot(pow(c, vec3(2.2)), vec3(0.2126, 0.7152, 0.0722)); }

/** The distance to the edge of the capsule (above 0 outside), and the way out of it. */
float capsule(vec2 p, out vec2 normal) {
  float radius = min(halfSize.x, halfSize.y);
  vec2 axis = halfSize - radius;
  vec2 out_ = p - clamp(p, -axis, axis);
  float far = length(out_);
  normal = far > 0.0 ? out_ / far : vec2(0.0, 1.0);
  return far - radius;
}

void main() {
  vec2 normal;
  if (shadows) {
    float below = max(0.0, capsule(at - vec2(0.0, 5.0 * unit), normal)) / (8.0 * unit);
    float edge = max(0.0, capsule(at, normal)) / 1.5;
    float dark = shadow * (exp(-below * below * 0.5) + 0.6 * exp(-edge * edge)) * fade;
    color = vec4(0.0, 0.0, 0.0, dark * smoothstep(-pixel, pixel, capsule(at, normal)));
    return;
  }
  float distance_ = capsule(at, normal);
  float mask = 1.0 - smoothstep(-0.5 * pixel, 0.5 * pixel, distance_);
  if (mask * fade <= 0.0) discard;

  float deep = max(-distance_, 0.0) / unit;
  float rim = exp(-deep * 0.8);
  float amount = (1.0 - exp(-deep * 0.1)) * 0.01 + exp(-deep * 0.15) * 0.02 + rim * 0.05;
  vec2 border = (halfSize - abs(at)) / unit;
  amount += exp(-max(border.x, border.y) * 0.3) * 0.02;
  float ripple = sin(deep * unit / (2.0 * min(halfSize.x, halfSize.y)) * 25.0) * 0.1 * rim;
  vec2 bent = (normal * amount + vec2(-normal.y, normal.x) * ripple) * bend * pictureSize;
  // The bend squeezes much of the picture into the few pixels of the rim. One read there would pick stray dots, so nine cover the pixel.
  vec2 from = (middle + at + bent) / size, right = dFdx(from) / 3.0, under = dFdy(from) / 3.0;
  vec3 c = vec3(0.0);
  for (float i = -1.0; i <= 1.0; i += 1.0) for (float j = -1.0; j <= 1.0; j += 1.0) c += texture(behind, from + i * right + j * under).rgb;
  c /= 9.0;

  // The library's tint is white, and grey at the bottom. A dense one goes to a dark grey, so that a white icon stays on it.
  float down = at.y / (2.0 * halfSize.y) + 0.5;
  vec3 body = mix(vec3(mix(1.0, 0.7, down)), vec3(0.24, 0.24, 0.26), smoothstep(0.25, 0.8, tint));
  c = mix(mix(c, body, tint), mean, tint * 0.3 * (1.0 - tint));

  // The scrim of scrim.ts, from the picture behind this very pane.
  float bright = mix(luminance(mix(mean, body, tint)), luminance(c), 0.25);
  float black = bright > scrim.x ? min(scrim.y, 1.0 - pow(scrim.x / bright, 1.0 / 2.2)) : 0.0;
  c *= 1.0 - black * scrim.z;

  // The light comes from the top left. A little of it leaves at the opposite edge.
  float facing = dot(normal, normalize(vec2(-0.5, -1.0)));
  float lit = 0.22 + 0.78 * pow(max(facing, 0.0), 1.5) + 0.3 * pow(max(-facing, 0.0), 2.0);
  float line = exp(-max(-distance_, 0.0) / 0.9) * 0.55 + rim * 0.12 + exp(-deep / 6.0) * 0.06;
  c = mix(c, vec3(1.0), clamp(line * lit * light, 0.0, 1.0));

  color = vec4(c * mask * fade, mask * fade);
}`
