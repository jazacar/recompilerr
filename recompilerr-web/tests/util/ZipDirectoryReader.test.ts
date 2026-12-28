import { describe, expect, it } from 'vitest';
import { ZipDirectoryReader } from '../../src/util/ZipDirectoryReader';
import { sampleZip } from '../fakes/sampleZip';

const NAMES = ['Sample [01000000DEAD0000].nsp', 'extra/Leeme ñ.txt'];
const read = (...parts: BlobPart[]) => ZipDirectoryReader.readNames(new Blob(parts));

describe('ZipDirectoryReader', () => {
  it.each([
    ['plain', {}],
    ['ZIP64', { zip64: true }],
    ['encrypted', { encrypted: true }],
    ['with a comment', { comment: 'PK\x05\x06 and more text, longer than a record' }],
    ['with an end record in its comment', { comment: `PK\x05\x06${'\0'.repeat(18)}and more text` }],
    ['ZIP64 with the longest comment', { zip64: true, comment: 'x'.repeat(0xffff) }],
  ])('reads the names of a %s archive', async (_kind, options) => {
    expect(await read(sampleZip(NAMES, options))).toEqual({ names: NAMES, complete: true });
  });

  it('reads an empty archive', async () => {
    expect(await read(sampleZip([]))).toEqual({ names: [], complete: true });
  });

  it('only reads the end of a large file', async () => {
    const zip = sampleZip(NAMES);
    const file = new Blob([zip]);
    const reads: number[] = [];
    const slice = file.slice.bind(file);
    file.slice = (start = 0, end = file.size) => {
      reads.push(end - start);
      return slice(start, end);
    };
    await ZipDirectoryReader.readNames(file);
    expect(reads).toHaveLength(2);
    expect(reads[1]).toBeLessThan(zip.length);
  });

  it('gives nothing for a file that is not a complete .zip', async () => {
    const plain = sampleZip(NAMES);
    const zip64 = sampleZip(NAMES, { zip64: true });
    const badOffset = plain.slice();
    new DataView(badOffset.buffer).setUint32(plain.length - 6, 0, true);
    for (const content of [
      '',
      'text',
      'not a zip '.repeat(20_000),
      plain.slice(0, plain.length - 10),
      plain.slice(40),
      zip64.slice(40),
      badOffset,
    ]) {
      expect(await read(content)).toBeNull();
    }
  });

  it('keeps the names closest to the root when there are too many', async () => {
    const deep = Array.from({ length: 6000 }, (_, i) => `a/b/${i}.bin`);
    const result = await read(sampleZip([...deep, 'a/game.nsp', 'root.nsp']));
    expect(result?.complete).toBe(false);
    expect(result?.names).toHaveLength(5000);
    expect(result?.names.slice(0, 3)).toEqual(['root.nsp', 'a/game.nsp', 'a/b/0.bin']);
  });

  it('leaves out what does not fit in a request', async () => {
    // Two bytes for each letter
    expect(await read(sampleZip(['ñ'.repeat(513), 'ok.nsp']))).toEqual({
      names: ['ok.nsp'],
      complete: false,
    });
    const long = Array.from({ length: 4000 }, (_, i) => `${i}-${'"'.repeat(900)}`);
    const result = await read(sampleZip(long));
    expect(result?.complete).toBe(false);
    expect(new Blob([JSON.stringify(result?.names)]).size).toBeLessThan(2 * 1024 * 1024);
  });
});
