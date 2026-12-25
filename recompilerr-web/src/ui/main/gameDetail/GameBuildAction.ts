/** Request that changes the build of the game. Only one runs at a time. */
export type GameBuildAction = 'recompile' | 'target' | 'missing' | 'search';
