import type { Commit } from "./types.ts";

/** A line through half of a row, from one lane to another. */
export interface Bit { from: number; to: number; top: boolean; color: number }
export interface Spot { lane: number; color: number; bits: Bit[] }

/**
 * Where each commit goes, and the lines through its row. The commits come newest first, so every
 * lane is waiting for the commit its line leads to. Color 0 is the line the user's folder is on.
 */
export function lay(commits: Commit[], head: string | null): Spot[] {
  let colors = 1;
  /** `drawn` is false for a lane that's only being kept free. */
  const lanes: ({ id: string; color: number; drawn: boolean } | null)[] = [];
  // The user's own line stays on the left, also below branches that are further along.
  if (head && commits.some((c) => c.id === head)) lanes.push({ id: head, color: 0, drawn: false });
  const free = () => { const i = lanes.indexOf(null); return i < 0 ? lanes.length : i; };
  return commits.map((c) => {
    const bits: Bit[] = [], waiting = lanes.flatMap((l, i) => l?.id === c.id ? [i] : []);
    const lane = waiting[0] ?? free(), color = lanes[lane]?.color ?? colors++;
    lanes.forEach((l, i) => { if (l?.drawn) bits.push({ from: i, to: l.id === c.id ? lane : i, top: true, color: l.color }); });
    for (const i of waiting) lanes[i] = null;
    lanes[lane] = null;
    lanes.forEach((l, i) => { if (l?.drawn) bits.push({ from: i, to: i, top: false, color: l.color }); });
    c.parents.forEach((id, n) => {
      // The first parent carries on the line. The others were merged in, and may have one already.
      let to = n ? lanes.findIndex((l) => l?.id === id) : lane;
      if (to < 0) to = free();
      const there = lanes[to] ?? { id, color: n ? colors++ : color, drawn: true };
      there.drawn = true;
      lanes[to] = there;
      bits.push({ from: lane, to, top: false, color: there.color });
    });
    // So that a lane that ended doesn't keep the ones after it apart.
    while (lanes.length && !lanes.at(-1)) lanes.pop();
    return { lane, color, bits };
  });
}
