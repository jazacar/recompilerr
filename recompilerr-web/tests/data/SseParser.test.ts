import { describe, expect, it } from 'vitest';
import { SseParser } from '../../src/data/remote/SseParser';

const bytes = (text: string) => new TextEncoder().encode(text);
const parse = (text: string) => new SseParser().push(bytes(text));

describe('SseParser', () => {
  it('gives each message when its empty line arrives', () => {
    const parser = new SseParser();
    expect(parser.push(bytes('event: a\ndata: 1\n'))).toEqual([]);
    expect(parser.push(bytes('\nevent: b\ndata: 2\n\ndata: 3\n\n'))).toEqual([
      { event: 'a', data: '1' },
      { event: 'b', data: '2' },
      { event: 'message', data: '3' },
    ]);
  });

  it.each([
    ['LF', '\n'],
    ['CR', '\r'],
    ['CRLF', '\r\n'],
  ])('reads the same with %s, cut at any two bytes', (_name, end) => {
    const all = bytes(
      ['event: game', 'data: {"title":"Pokémon 🎮",', 'data: "n":1}', '', ': ping', '', 'data: €', '', ''].join(end),
    );
    const expected = [
      { event: 'game', data: '{"title":"Pokémon 🎮",\n"n":1}' },
      { event: 'message', data: '€' },
    ];
    for (let a = 0; a <= all.length; a += 1) {
      for (let b = a; b <= all.length; b += 1) {
        const parser = new SseParser();
        const parts = [all.slice(0, a), all.slice(a, b), all.slice(b)];
        expect(parts.flatMap((part) => parser.push(part))).toEqual(expected);
      }
    }
  });

  it('gives a message at once when it ends with CR', () => {
    const parser = new SseParser();
    expect(parser.push(bytes('data: 1\r\r'))).toEqual([{ event: 'message', data: '1' }]);
    expect(parser.push(bytes('\ndata: 2\r\n\r\n'))).toEqual([{ event: 'message', data: '2' }]);
  });

  it('ignores comments, unknown fields and messages without data', () => {
    expect(parse(': ping\n\nevent: empty\n\nother: x\ndata\n\n')).toEqual([
      { event: 'message', data: '' },
    ]);
  });

  it('removes only one space after the colon, and a BOM', () => {
    expect(parse('\uFEFFdata:  a: b\ndata:c\n\n')).toEqual([{ event: 'message', data: ' a: b\nc' }]);
  });

  it('keeps the last id of a complete message, and the time to wait', () => {
    const parser = new SseParser();
    parser.push(bytes('id: 7\nretry: 2500\ndata: x\n\nid: 8\ndata: cut'));
    expect(parser.lastEventId).toBe('7');
    expect(parser.retry).toBe(2500);
    parser.push(bytes('\n\nretry: soon\nid: a\0b\ndata: y\n\n'));
    expect(parser.lastEventId).toBe('8');
    expect(parser.retry).toBe(2500);
  });
});
