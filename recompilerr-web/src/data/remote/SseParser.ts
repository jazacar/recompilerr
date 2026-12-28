import type { SseMessage } from './SseMessage';

/** Reads the `text/event-stream` format from the bytes of one connection, cut at any point. */
export class SseParser {
  /** Last `id` of the server, to go on from it in the next connection. */
  lastEventId = '';
  /** Milliseconds that the server asks to wait before a reconnection. */
  retry: number | null = null;

  // Keeps an incomplete character until its other bytes arrive, and removes a BOM
  private readonly decoder = new TextDecoder();
  private line = '';
  private afterCr = false;
  private event = '';
  private id = '';
  private data: string[] = [];

  push(chunk: Uint8Array): SseMessage[] {
    const text = this.decoder.decode(chunk, { stream: true });
    const messages: SseMessage[] = [];
    let start = 0;
    for (const { 0: end, index } of text.matchAll(/\r\n|\r|\n/g)) {
      // The second half of a CRLF that was cut in the middle
      if (index === 0 && end === '\n' && this.afterCr) {
        start = 1;
        continue;
      }
      const message = this.endLine(this.line + text.slice(start, index));
      if (message) messages.push(message);
      this.line = '';
      start = index + end.length;
    }
    this.line += text.slice(start);
    if (text) this.afterCr = text.endsWith('\r');
    return messages;
  }

  private endLine(line: string): SseMessage | null {
    if (line === '') return this.endMessage();
    const colon = line.indexOf(':');
    // A comment, which is also what the server sends to keep the connection alive
    if (colon === 0) return null;
    const field = colon < 0 ? line : line.slice(0, colon);
    const value = colon < 0 ? '' : line.slice(colon + 1).replace(/^ /, '');
    if (field === 'event') this.event = value;
    else if (field === 'data') this.data.push(value);
    else if (field === 'id' && !value.includes('\0')) this.id = value;
    else if (field === 'retry' && /^\d+$/.test(value)) this.retry = Number(value);
    return null;
  }

  private endMessage(): SseMessage | null {
    const { event, data } = this;
    this.lastEventId = this.id;
    this.event = '';
    this.data = [];
    return data.length > 0 ? { event: event || 'message', data: data.join('\n') } : null;
  }
}
