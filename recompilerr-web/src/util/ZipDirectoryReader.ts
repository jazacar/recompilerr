import type { ZipEntryNames } from './ZipEntryNames';

const END_SIGNATURE = 0x06054b50;
const END_SIZE = 22;
const MAX_COMMENT = 0xffff;
const ZIP64_LOCATOR_SIGNATURE = 0x07064b50;
const ZIP64_LOCATOR_SIZE = 20;
const ZIP64_END_SIGNATURE = 0x06064b50;
const ZIP64_END_SIZE = 56;
const ENTRY_SIGNATURE = 0x02014b50;
const ENTRY_SIZE = 46;
/** A larger list is not worth the memory of the browser. */
const MAX_DIRECTORY_BYTES = 64 * 1024 * 1024;

/** The limits of `POST /api/v1/consoles/detect`, with some space left for the rest of the body. */
const MAX_NAMES = 5000;
const MAX_NAME_BYTES = 1024;
const MAX_TOTAL_BYTES = 2 * 1024 * 1024 - 8 * 1024;

async function readBytes(file: Blob, start: number, end: number): Promise<DataView> {
  return new DataView(await file.slice(start, end).arrayBuffer());
}

/** Where the list of files of the archive is. */
async function findDirectory(file: Blob): Promise<{ offset: number; size: number } | null> {
  const tailStart = Math.max(0, file.size - END_SIZE - MAX_COMMENT - ZIP64_LOCATOR_SIZE);
  const tail = await readBytes(file, tailStart, file.size);
  let end = tail.byteLength - END_SIZE;
  // Its comment ends the file, so that a comment with the same bytes is not taken for the record
  const isEnd = (at: number) =>
    tail.getUint32(at, true) === END_SIGNATURE &&
    at + END_SIZE + tail.getUint16(at + 20, true) === tail.byteLength;
  while (end >= 0 && !isEnd(end)) end -= 1;
  if (end < 0) return null;

  const locator = end - ZIP64_LOCATOR_SIZE;
  if (locator >= 0 && tail.getUint32(locator, true) === ZIP64_LOCATOR_SIGNATURE) {
    const at = Number(tail.getBigUint64(locator + 8, true));
    const record = await readBytes(file, at, at + ZIP64_END_SIZE);
    if (record.byteLength < ZIP64_END_SIZE || record.getUint32(0, true) !== ZIP64_END_SIGNATURE) {
      return null;
    }
    return {
      size: Number(record.getBigUint64(40, true)),
      offset: Number(record.getBigUint64(48, true)),
    };
  }
  return { size: tail.getUint32(end + 12, true), offset: tail.getUint32(end + 16, true) };
}

/** The names that fit in a request. The files closest to the root say more about the console. */
function selectNames(all: string[]): ZipEntryNames {
  const encoder = new TextEncoder();
  const bytes = (text: string) => encoder.encode(text).length;
  const depth = (name: string) => name.split('/').length;
  const names: string[] = [];
  let total = 0;
  const sorted = all
    .map((name) => ({ name, depth: depth(name) }))
    .sort((a, b) => a.depth - b.depth);
  for (const { name } of sorted) {
    if (names.length === MAX_NAMES) break;
    if (bytes(name) > MAX_NAME_BYTES) continue;
    // With its quotes and its comma
    total += bytes(JSON.stringify(name)) + 1;
    if (total > MAX_TOTAL_BYTES) break;
    names.push(name);
  }
  return { names, complete: names.length === all.length };
}

export const ZipDirectoryReader = {
  /**
   * The names in a .zip of any size. Only reads the list at its end, which is not encrypted even if
   * the files are. Null if the list cannot be read.
   */
  async readNames(file: Blob): Promise<ZipEntryNames | null> {
    const directory = await findDirectory(file);
    if (!directory || directory.size > MAX_DIRECTORY_BYTES) return null;
    if (directory.offset + directory.size > file.size) return null;
    const list = await readBytes(file, directory.offset, directory.offset + directory.size);
    const decoder = new TextDecoder();
    const names: string[] = [];
    let at = 0;
    while (at < list.byteLength) {
      if (at + ENTRY_SIZE > list.byteLength || list.getUint32(at, true) !== ENTRY_SIGNATURE) {
        return null;
      }
      const nameEnd = at + ENTRY_SIZE + list.getUint16(at + 28, true);
      if (nameEnd > list.byteLength) return null;
      names.push(decoder.decode(new Uint8Array(list.buffer, at + ENTRY_SIZE, nameEnd - at - ENTRY_SIZE)));
      at = nameEnd + list.getUint16(at + 30, true) + list.getUint16(at + 32, true);
    }
    return selectNames(names);
  },
};
