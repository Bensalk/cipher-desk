#version 460 core

// Turns a part of a video picture into screen colours on the graphics chip.
//
// `uPlanes` holds the part in the video's own colours, four bytes to a texel,
// laid out as described in rust/core/src/planes.rs: `uRows` rows of
// brightness, then rows with U in the first half and V in the second.
// The formula is the one the processor uses (rust/third_party/ironrdp-egfx,
// put_pixel), so both give the same picture.

#include <flutter/runtime_effect.glsl>

precision highp float;

uniform vec2 uOrigin;   // where the first byte's pixel is on the canvas
uniform float uStride;  // bytes per row
uniform float uRows;    // rows of brightness
uniform vec2 uTexels;   // size of uPlanes
uniform sampler2D uPlanes;

out vec4 fragColor;

float byteAt(float column, float row) {
  float texel = floor(column / 4.0);
  float part = column - texel * 4.0;
  vec4 four = floor(texture(uPlanes, (vec2(texel, row) + 0.5) / uTexels) * 255.0 + 0.5);
  if (part < 0.5) return four.r;
  if (part < 1.5) return four.g;
  if (part < 2.5) return four.b;
  return four.a;
}

void main() {
  vec2 at = floor(FlutterFragCoord().xy) - uOrigin;
  vec2 pair = floor(at / 2.0);
  float luma = byteAt(at.x, at.y) * 256.0;
  float u = byteAt(pair.x, uRows + pair.y) - 128.0;
  float v = byteAt(pair.x + uStride / 2.0, uRows + pair.y) - 128.0;
  vec3 colour = vec3(
    luma + 403.0 * v,
    luma - 48.0 * u - 120.0 * v,
    luma + 475.0 * u
  );
  fragColor = vec4(clamp(floor(colour / 256.0), 0.0, 255.0) / 255.0, 1.0);
}
