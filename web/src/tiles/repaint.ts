// Resets first: a repaint starts from the last draw's state, so the scale would compound.
export function repeatable<
  Context extends CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D,
>(
  context: Context,
  ratio: number,
  draw: (context: Context) => void,
): () => void {
  return () => {
    context.reset();
    context.scale(ratio, ratio);
    draw(context);
  };
}
