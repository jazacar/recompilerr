export interface UpdateGameRequest {
  title?: string;
  clear_cover?: boolean;
  /** Clears the projects of the game. A server from before this field ignores it. */
  console_id?: string;
}
