export interface TerminalLogScrollAnchor {
  hasLayout: boolean;
  prevScrollHeight: number;
  prevCount: number;
  candidates: { index: number; offsetWithinViewport: number }[];
}
