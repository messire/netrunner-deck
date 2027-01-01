/**
 * Zen's hand for the common icon outlines (#234): every line becomes a brush stroke, full where
 * the brush is set down and thin where it lifts; the edges of a silhouette swell a little, as a cut
 * seal's do. The same outline always gives the same stroke.
 */
import type { Drawing } from "../../icons";

type P = [x: number, y: number];
const n = (v: number) => String(Math.round(v * 100) / 100);

/** The outline's subpaths as points; a curve in `steps` pieces. */
function trace(d: string, steps = 8): { pts: P[]; closed: boolean; curved: boolean }[] {
  const out: { pts: P[]; closed: boolean; curved: boolean }[] = [];
  let at: P = [0, 0];
  for (const m of d.matchAll(/([MLHVCZ])([^MLHVCZ]*)/g)) {
    const a = (m[2].match(/-?[\d.]+/g) ?? []).map(Number), sub = out[out.length - 1];
    if (m[1] === "M") { at = [a[0], a[1]]; out.push({ pts: [at], closed: false, curved: false }); continue; }
    if (m[1] === "Z") { sub.closed = true; at = sub.pts[0]; continue; }
    if (m[1] === "C") {
      sub.curved = true;
      for (let i = 0; i < a.length; i += 6) {
        const p0 = at;
        for (let s = 1; s <= steps; s++) {
          const t = s / steps, u = 1 - t, b = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
          sub.pts.push([0, 1].map((k) => b[0] * p0[k] + b[1] * a[i + k] + b[2] * a[i + 2 + k] + b[3] * a[i + 4 + k]) as P);
        }
        at = [a[i + 4], a[i + 5]];
      }
      continue;
    }
    at = m[1] === "H" ? [a[0], at[1]] : m[1] === "V" ? [at[0], a[0]] : [a[0], a[1]];
    sub.pts.push(at);
  }
  return out;
}

const angle = (a: P, b: P) => Math.atan2(b[1] - a[1], b[0] - a[0]);
/** Where the line turns sharply the brush is set down anew. */
function strokes(pts: P[]): P[][] {
  const out: P[][] = [[pts[0]]];
  for (let i = 1; i < pts.length; i++) {
    out[out.length - 1].push(pts[i]);
    if (i + 1 === pts.length) break;
    const turn = Math.abs(((angle(pts[i], pts[i + 1]) - angle(pts[i - 1], pts[i]) + 3 * Math.PI) % (2 * Math.PI)) - Math.PI);
    if (turn > 0.6) out.push([pts[i]]);
  }
  return out;
}

/** One stroke's outline: `press` wide at its start, half of it at its end. */
function stroke(pts: P[], press: number): string {
  const len = [0];
  for (let i = 1; i < pts.length; i++) len.push(len[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
  const all = len[len.length - 1] || 1, first = angle(pts[0], pts[1]), last = angle(pts[pts.length - 2], pts[pts.length - 1]);
  const line = pts.map((p) => [...p] as P);
  // The ends stand out a little, so strokes that meet close their corner.
  line[0] = [line[0][0] - Math.cos(first) * press * 0.35, line[0][1] - Math.sin(first) * press * 0.35];
  const end = line[line.length - 1];
  line[line.length - 1] = [end[0] + Math.cos(last) * press * 0.3, end[1] + Math.sin(last) * press * 0.3];
  const side = (s: 1 | -1) => line.map((p, i) => {
    const a = i === 0 ? first : i === line.length - 1 ? last : Math.atan2(line[i + 1][1] - line[i - 1][1], line[i + 1][0] - line[i - 1][0]);
    const half = (press / 2) * (1 - 0.5 * (len[i] / all));
    return `${n(p[0] - Math.sin(a) * half * s)} ${n(p[1] + Math.cos(a) * half * s)}`;
  });
  return `M${[...side(1), ...side(-1).reverse()].join("L")}Z`;
}

/** A silhouette whose long edges swell and give way in turn. */
function swell(d: string): string {
  return trace(d, 4).map(({ pts, curved }) => {
    if (curved) return `M${pts.map((p) => p.map(n).join(" ")).join("L")}Z`;
    return `M${pts[0].map(n).join(" ")}${pts.map((p, i) => {
      const q = pts[(i + 1) % pts.length], l = Math.hypot(q[0] - p[0], q[1] - p[1]);
      const by = l < 4 ? 0 : (i % 2 ? -0.3 : 0.45);
      return `Q${n((p[0] + q[0]) / 2 + ((q[1] - p[1]) / (l || 1)) * by)} ${n((p[1] + q[1]) / 2 - ((q[0] - p[0]) / (l || 1)) * by)} ${q.map(n).join(" ")}`;
    }).join("")}Z`;
  }).join("");
}

/** An outline drawn with the brush: `press` is its width where it is set down. */
export const ink = (press: number) => (d: Drawing): Drawing => ({
  ...(d.line ? { ink: trace(d.line).flatMap((s) => strokes(s.closed ? [...s.pts, s.pts[0]] : s.pts)).filter((s) => s.length > 1).map((s) => stroke(s, press)).join("") } : {}),
  ...(d.fill ? { fill: swell(d.fill) } : {}),
});
