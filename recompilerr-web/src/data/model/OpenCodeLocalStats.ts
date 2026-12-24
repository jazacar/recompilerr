export interface OpenCodeLocalStats {
  sessions: number;
  prompts: number;
  input_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  cache_read_tokens: number;
  cost_usd: number;
}
