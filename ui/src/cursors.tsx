import { Logo } from "./bits.tsx";

/** Every agent's cursor is the same arrow with the same edge. Only its colors change, and those come from the maker's own branding. */
interface Paint { tag: string; body: string; edge: string; ink: string; line?: string; logo?: string }
const paint = (tag: string, more: Partial<Paint> = {}): Paint => ({ tag, body: tag, edge: "rgba(0,0,0,.55)", ink: "#101010", ...more });
const PAINT: Record<string, Paint> = {
  claude: paint("#FF8E6E"), codex: paint("#74ADFF"), antigravity: paint("#4FD6B4"), opencode: paint("#C9CCD1"), local: paint("#F2C04C"),
  grok: paint("#050505", { edge: "#FFFFFF", ink: "#FFFFFF", line: "rgba(255,255,255,.3)" }),
  devin: paint("#317CFF", { body: "#101116", edge: "#317CFF" }),
  hermes: paint("#0000F2", { edge: "#FFFFFF", ink: "#FFFFFF", line: "rgba(255,255,255,.3)" }),
  muse: paint("#FFFFFF", { edge: "#0064E8", line: "rgba(0,100,232,.35)", logo: "#0064E8" }),
};
/** For agents Orson doesn't know. */
const SPARE = ["#E39AEC", "#B7A2FF", "#FF8FB8", "#B5DF62", "#6FDCF2"].map((c) => paint(c));
export const paintOf = (agent: string): Paint => PAINT[agent] ?? SPARE[[...agent].reduce((n, c) => (n * 31 + c.charCodeAt(0)) >>> 0, 7) % SPARE.length]!;
/** Their name in words on black, where some of the colors would be too dark to read. */
export const inkOf = (agent: string) => ({ grok: "#FFFFFF", devin: "#7FAEFF", hermes: "#9A9AFF" })[agent] ?? paintOf(agent).tag;

const ARROW = "M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z";
export const Arrow = ({ agent, size = 24 }: { agent: string; size?: number }) => {
  const p = paintOf(agent);
  return <svg className="arrow" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true"><path d={ARROW} fill={p.body} stroke={p.edge} strokeWidth="1.7" strokeLinejoin="round" /></svg>;
};
export const NameTag = ({ agent, name }: { agent: string; name: string }) => {
  const p = paintOf(agent);
  // OpenCode's brand rules want its logo no smaller than 16 by 20, which doesn't fit here.
  return <span className="nametag" style={{ background: p.tag, color: p.ink, boxShadow: p.line && `inset 0 0 0 1px ${p.line}`, paddingLeft: agent === "opencode" ? 8 : 6 }}>
    {agent !== "opencode" && <span style={{ display: "inline-flex", color: p.logo }}><Logo agent={agent} size={12} /></span>}{name}</span>;
};
