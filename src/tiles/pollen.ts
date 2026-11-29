import {
  DISPLAY_FULL,
  FULL_COVER,
  FULL_DENSITY,
  LAYERS,
} from "../pollen/scale";
import { GENUS_COLORS } from "../tree-cover/genus";
import { assemble, type Cut, cutFor } from "./magnify";
import type { PollenParams, TileCoords } from "./protocol";
import type { TileRenderer } from "./renderer";
import { themeName } from "./theme";

// The pollen layer: hue says which tree, strength how much (crates/tiler/src/pollen_field.rs).

const TILE_SIZE = 256;
// The opacity a full-strength pixel reaches, above the canopy ramp's so the hues carry.
const LIGHT_ALPHA = 0.85;
const DARK_ALPHA = 0.8;
const SAMPLERS = ["data0", "data1", "data2", "data3"] as const;

// Linear light, so the shader's blend of two hues doesn't darken between them.
const LINEAR_PALETTE: readonly (readonly [number, number, number])[] =
  GENUS_COLORS.map(({ red, green, blue }) => [
    (red / 255) ** 2.2,
    (green / 255) ** 2.2,
    (blue / 255) ** 2.2,
  ]);

const VERTEX = `#version 300 es
in vec2 point;
void main() { gl_Position = vec4(point, 0.0, 1.0); }`;

const FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D data0;
uniform sampler2D data1;
uniform sampler2D data2;
uniform sampler2D data3;
uniform uint present; // the texture units this tile uploaded; the rest hold a stale tile
uniform int size;
uniform float ratio;
uniform float sourceScale; // tile pixels per source pixel
uniform float margin; // source pixels of neighbor data around the tile
uniform float patchSize;
uniform vec4 levels[3]; // per slot: state × on, slot 11 its weighted mix
uniform vec3 slotPalette[12]; // linear light
uniform bool dark;
uniform float maxAlpha;
out vec4 color;

const float FULL_DENSITY = ${FULL_DENSITY.toFixed(4)};
const float FULL_COVER = ${FULL_COVER.toFixed(4)};
const float DISPLAY_FULL = ${DISPLAY_FULL.toFixed(4)};
// The genus wash's ramp, less washed out and less darkened: each tree's hue must stay readable
// where it leads, over a basemap the wash's softer values let show through as brown.
const float PALE = 0.25;
const float DEEP_LIGHT = 0.92;
const float DEEP_DARK = 1.15;

bool has(int unit) { return (present & (1u << uint(unit))) != 0u; }

vec3 shade(vec3 hue, float level) {
  vec3 sparse = mix(hue, vec3(dark ? 0.12 : 1.0), PALE);
  vec3 dense = hue * (dark ? DEEP_DARK : DEEP_LIGHT);
  return clamp(mix(sparse, dense, level), 0.0, 1.0);
}

void main() {
  vec2 at = vec2(gl_FragCoord.x, float(size) - gl_FragCoord.y) / ratio;
  vec2 uv = (margin + at / sourceScale) / patchSize;
  vec3 s0 = has(0) ? texture(data0, uv).rgb : vec3(0.0);
  vec3 s1 = has(1) ? texture(data1, uv).rgb : vec3(0.0);
  vec3 s2 = has(2) ? texture(data2, uv).rgb : vec3(0.0);
  vec3 s3 = has(3) ? texture(data3, uv).rgb : vec3(0.0);
  // Matrices, not float[12]: ANGLE fills a local array with a bare float[12](...), which Mali rejects.
  mat3x4 root = mat3x4(vec4(s0, s1.r), vec4(s1.gb, s2.rg), vec4(s2.b, s3));
  mat3x4 level = mat3x4(0.0);
  float total = 0.0;
  for (int id = 0; id < 12; id++) {
    float full = id == 11 ? FULL_COVER : FULL_DENSITY;
    float value = root[id / 4][id % 4];
    level[id / 4][id % 4] = value * value * full * levels[id / 4][id % 4]; // baked square-rooted
    total += level[id / 4][id % 4];
  }
  if (total <= 0.0) {
    color = vec4(0.0);
    return;
  }
  vec3 mixed = vec3(0.0);
  float weight = 0.0;
  for (int id = 0; id < 12; id++) {
    // The fourth power of the share, so a street takes its leading source's clean hue.
    float share = level[id / 4][id % 4] / total;
    float squared = share * share;
    mixed += slotPalette[id] * squared * squared;
    weight += squared * squared;
  }
  vec3 hue = pow(mixed / weight, vec3(1.0 / 2.2));
  float strength = pow(min(1.0, total / DISPLAY_FULL), 0.5);
  float alpha = maxAlpha * strength;
  color = vec4(shade(hue, strength) * alpha, alpha); // premultiplied, matching the canvas
}`;

const UNIFORMS = [
  ...SAMPLERS,
  "present",
  "size",
  "ratio",
  "sourceScale",
  "margin",
  "patchSize",
  "levels",
  "slotPalette",
  "dark",
  "maxAlpha",
] as const;

// Thrown for the layers menu to report, and logged, since a tile error reaches no console.
function failed(log: string | null): Error {
  const error = new Error(`pollen shader failed: ${log || "no log"}`);
  console.error(error.message);
  return error;
}

function compile(gl: WebGL2RenderingContext): WebGLProgram {
  const program = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, VERTEX],
    [gl.FRAGMENT_SHADER, FRAGMENT],
  ] as const) {
    const shader = gl.createShader(type);
    if (!shader) {
      throw new Error("no shader");
    }
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      throw failed(gl.getShaderInfoLog(shader));
    }
    gl.attachShader(program, shader);
    gl.deleteShader(shader);
  }
  gl.bindAttribLocation(program, 0, "point");
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    throw failed(gl.getProgramInfoLog(program));
  }
  return program;
}

// The source patches go up as they are, and the GPU magnifies them.
class Painter {
  readonly canvas: OffscreenCanvas;
  private readonly gl: WebGL2RenderingContext;
  private readonly program: WebGLProgram;
  private readonly textures: WebGLTexture[];
  private readonly uniforms: Record<
    (typeof UNIFORMS)[number],
    WebGLUniformLocation | null
  >;
  private present = 0;

  constructor(readonly size: number) {
    this.canvas = new OffscreenCanvas(size, size);
    const gl = this.canvas.getContext("webgl2", {
      alpha: true,
      premultipliedAlpha: true,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: true, // the compose reads it back after the draw has returned
    });
    if (!gl) {
      throw new Error("no webgl2");
    }
    this.gl = gl;
    this.program = compile(gl);
    gl.useProgram(this.program);
    this.uniforms = Object.fromEntries(
      UNIFORMS.map((name) => [name, gl.getUniformLocation(this.program, name)]),
    ) as Painter["uniforms"];
    for (const [unit, name] of SAMPLERS.entries()) {
      gl.uniform1i(this.uniforms[name], unit);
    }

    const quad = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, quad);
    gl.bufferData(
      gl.ARRAY_BUFFER,
      new Float32Array([-1, -1, 3, -1, -1, 3]), // one oversized triangle covering the clip square
      gl.STATIC_DRAW,
    );
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);

    // Data, not color: neither premultiplied nor color-converted on upload.
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.pixelStorei(
      gl.UNPACK_COLORSPACE_CONVERSION_WEBGL,
      gl.NONE as unknown as number,
    );
    this.textures = SAMPLERS.map((_name, unit) => {
      const texture = gl.createTexture();
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      return texture;
    });
  }

  get lost(): boolean {
    return this.gl.isContextLost();
  }

  dispose(): void {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }

  begin(): void {
    this.present = 0;
  }

  upload(unit: number, patch: OffscreenCanvas): void {
    const { gl } = this;
    this.present |= 1 << unit;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[unit]);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, patch);
  }

  paint(cut: Cut, ratio: number, params: PollenParams): void {
    const { gl, size, uniforms } = this;
    gl.useProgram(this.program);
    gl.uniform1ui(uniforms.present, this.present);
    gl.uniform1i(uniforms.size, size);
    gl.uniform1f(uniforms.ratio, ratio);
    gl.uniform1f(uniforms.sourceScale, cut.scale);
    gl.uniform1f(uniforms.margin, cut.margin);
    gl.uniform1f(uniforms.patchSize, cut.size);
    gl.uniform4fv(uniforms.levels, new Float32Array(params.levels));
    gl.uniform3fv(
      uniforms.slotPalette,
      new Float32Array(params.colors.flatMap((index) => LINEAR_PALETTE[index])),
    );
    gl.uniform1i(uniforms.dark, themeName() === "dark" ? 1 : 0);
    gl.uniform1f(
      uniforms.maxAlpha,
      themeName() === "dark" ? DARK_ALPHA : LIGHT_ALPHA,
    );
    gl.viewport(0, 0, size, size);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
}

let painter: Painter | null = null;

function painterFor(size: number): Painter {
  if (painter?.lost) {
    painter = null; // a lost context cannot be revived, only replaced
  }
  if (painter?.size !== size) {
    painter?.dispose();
    painter = new Painter(size);
  }
  return painter;
}

interface Sources {
  cut: Cut;
  patches: (OffscreenCanvas | null)[]; // by packed layer
}

// Only the layers holding a slot in flower; none at all draws nothing and fetches nothing.
async function load(
  { url, maxNativeZoom, layers }: PollenParams,
  coords: TileCoords,
): Promise<Sources | null> {
  if (layers.length === 0) {
    return null;
  }
  const cut = cutFor(maxNativeZoom, coords, 0);
  const patches: (OffscreenCanvas | null)[] = Array.from(
    { length: LAYERS },
    () => null,
  );
  await Promise.all(
    layers.map(async (layer) => {
      const { patch, failed } = await assemble(
        url.replace("{layer}", String(layer)),
        cut,
      );
      // Thrown so the layers menu can report it; a failed neighbor only costs the edge context.
      if (!patch && failed) {
        throw new Error(`${url}: source tiles could not be fetched`);
      }
      patches[layer] = patch;
    }),
  );
  return patches.some((patch) => patch !== null) ? { cut, patches } : null;
}

export const pollenRenderer: TileRenderer<PollenParams, Sources | null> = {
  load,
  draw(context, sources, _coords, params, ratio) {
    if (!sources) {
      return;
    }
    const size = Math.round(TILE_SIZE * ratio);
    const painted = painterFor(size);
    painted.begin();
    for (const [unit, patch] of sources.patches.entries()) {
      if (patch) {
        painted.upload(unit, patch);
      }
    }
    painted.paint(sources.cut, ratio, params);
    // A context lost mid-tile makes `paint` a silent no-op, and Leaflet never re-requests a drawn tile.
    if (painted.lost) {
      throw new Error("pollen shader: the graphics context was lost mid-tile");
    }
    context.drawImage(painted.canvas, 0, 0, TILE_SIZE, TILE_SIZE);
  },
};
