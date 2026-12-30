import type { TileCoords } from "./protocol";

/** Split so the worker can drop a tile the map discarded mid-load; `load` is shared and cached. */
export interface TileRenderer<Params, Data> {
  load(params: Params, coords: TileCoords): Promise<Data>;
  draw(
    context: OffscreenCanvasRenderingContext2D,
    data: Data,
    coords: TileCoords,
    params: Params,
    ratio: number,
  ): void;
}

/** A renderer's vector twin: loads the same way, then encodes a vector tile instead of drawing. */
export interface TileEncoder<Params, Data> {
  load(params: Params, coords: TileCoords): Promise<Data>;
  encode(data: Data, coords: TileCoords, params: Params): Uint8Array;
}
