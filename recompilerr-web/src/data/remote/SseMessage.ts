export interface SseMessage {
  /** `message` when the server gives no name. */
  event: string;
  data: string;
}
