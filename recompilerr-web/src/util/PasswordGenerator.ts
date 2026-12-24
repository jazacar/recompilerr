const CHARSET = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789!@#$%';
const DEFAULT_LENGTH = 14;

// Largest multiple of the charset size that fits in a byte. Bytes at or above it are discarded:
// mapping them with the modulo operator would make the first characters more likely.
const UNBIASED_LIMIT = 256 - (256 % CHARSET.length);

export const PasswordGenerator = {
  CHARSET,

  generate(length: number = DEFAULT_LENGTH): string {
    const bytes = new Uint8Array(length);
    let password = '';
    while (password.length < length) {
      crypto.getRandomValues(bytes);
      for (const byte of bytes) {
        if (byte < UNBIASED_LIMIT && password.length < length) {
          password += CHARSET[byte % CHARSET.length];
        }
      }
    }
    return password;
  },
};
