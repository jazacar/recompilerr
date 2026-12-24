export type GameStatus =
  | 'uncompiled'
  | 'searching'
  | 'preparing'
  | 'queued'
  | 'recompiling'
  | 'ready'
  | 'update_available'
  | 'no_project_found'
  | 'failed';
