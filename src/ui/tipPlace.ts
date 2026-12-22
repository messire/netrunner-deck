/** Pure. Where a tooltip goes: beside its anchor, never over it, inside the window. */
export type TipSide = "left" | "right" | "top" | "bottom";
interface Box { left: number; top: number; width: number; height: number }

const OPPOSITE: Record<TipSide, TipSide> = { left: "right", right: "left", top: "bottom", bottom: "top" };

/**
 * The wanted side when the tip fits there, else the opposite one, else the
 * first of the other two that fits; with no room anywhere, the roomiest side.
 * Along the anchor's edge the tip is shifted to stay in the window.
 */
export function placeTip(anchor: Box, tip: { width: number; height: number }, win: { width: number; height: number }, want: TipSide, gap = 8, edge = 8): { left: number; top: number; side: TipSide } {
  const room: Record<TipSide, number> = {
    left: anchor.left - gap - edge - tip.width,
    right: win.width - (anchor.left + anchor.width) - gap - edge - tip.width,
    top: anchor.top - gap - edge - tip.height,
    bottom: win.height - (anchor.top + anchor.height) - gap - edge - tip.height,
  };
  const order: TipSide[] = [want, OPPOSITE[want], ...(["left", "right", "top", "bottom"] as const).filter((s) => s !== want && s !== OPPOSITE[want])];
  const side = order.find((s) => room[s] >= 0) ?? order.reduce((a, b) => (room[b] > room[a] ? b : a));
  const clamp = (v: number, size: number, max: number) => Math.max(edge, Math.min(v, max - size - edge));
  if (side === "left" || side === "right") {
    const left = side === "left" ? anchor.left - gap - tip.width : anchor.left + anchor.width + gap;
    return { left: Math.max(0, left), top: clamp(anchor.top, tip.height, win.height), side };
  }
  const top = side === "top" ? anchor.top - gap - tip.height : anchor.top + anchor.height + gap;
  return { left: clamp(anchor.left, tip.width, win.width), top: Math.max(0, top), side };
}
