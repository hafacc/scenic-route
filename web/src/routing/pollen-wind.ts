/** What a wind plan did, for the plan log. */
export interface WindStats {
  /** Edges given windy values. */
  nearEdges: number;
  /** Tile layers read this plan, not answered from the kept planes. */
  tilesFetched: number;
  /** Sampling the edges and computing the windy values, after the tiles are in. */
  windMs: number;
  /** Plans run on a wind field. */
  plans: number;
}
