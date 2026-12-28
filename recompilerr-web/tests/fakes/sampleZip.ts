/** A .zip with empty files, written by hand to choose the details that browsers cannot create. */
export function sampleZip(
  names: string[],
  options: { zip64?: boolean; encrypted?: boolean; comment?: string } = {},
): Uint8Array<ArrayBuffer> {
  const encoder = new TextEncoder();
  const parts: Uint8Array[] = [];
  let size = 0;
  const add = (part: Uint8Array) => {
    parts.push(part);
    size += part.length;
  };
  const record = (length: number, fill: (view: DataView) => void) => {
    const bytes = new Uint8Array(length);
    fill(new DataView(bytes.buffer));
    add(bytes);
  };
  const flags = 0x800 | (options.encrypted ? 1 : 0);
  const encoded = names.map((name) => encoder.encode(name));

  const offsets = encoded.map((name) => {
    const offset = size;
    record(30, (view) => {
      view.setUint32(0, 0x04034b50, true);
      view.setUint16(6, flags, true);
      view.setUint16(26, name.length, true);
    });
    add(name);
    return offset;
  });

  const directory = size;
  encoded.forEach((name, index) => {
    record(46, (view) => {
      view.setUint32(0, 0x02014b50, true);
      view.setUint16(8, flags, true);
      view.setUint16(28, name.length, true);
      view.setUint16(30, 4, true);
      view.setUint32(42, offsets[index], true);
    });
    add(name);
    // An extra field of an unknown kind
    add(new Uint8Array([0xfe, 0xca, 0, 0]));
  });
  const directorySize = size - directory;

  if (options.zip64) {
    const end = size;
    record(56, (view) => {
      view.setUint32(0, 0x06064b50, true);
      view.setBigUint64(4, 44n, true);
      view.setBigUint64(24, BigInt(names.length), true);
      view.setBigUint64(32, BigInt(names.length), true);
      view.setBigUint64(40, BigInt(directorySize), true);
      view.setBigUint64(48, BigInt(directory), true);
    });
    record(20, (view) => {
      view.setUint32(0, 0x07064b50, true);
      view.setBigUint64(8, BigInt(end), true);
      view.setUint32(16, 1, true);
    });
  }
  const comment = encoder.encode(options.comment ?? '');
  record(22, (view) => {
    const count = options.zip64 ? 0xffff : names.length;
    view.setUint32(0, 0x06054b50, true);
    view.setUint16(8, count, true);
    view.setUint16(10, count, true);
    view.setUint32(12, options.zip64 ? 0xffffffff : directorySize, true);
    view.setUint32(16, options.zip64 ? 0xffffffff : directory, true);
    view.setUint16(20, comment.length, true);
  });
  add(comment);

  const zip = new Uint8Array(size);
  let at = 0;
  for (const part of parts) {
    zip.set(part, at);
    at += part.length;
  }
  return zip;
}
