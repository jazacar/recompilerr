export interface GameLogEntry {
  level: 'info' | 'warn' | 'error' | 'ok';
  ts: string;
  msg: string;
}
