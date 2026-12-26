export interface StorageBarSegment {
  id: 'roms' | 'builds' | 'cache' | 'worker' | 'other';
  label: string;
  bytes: number;
  color: string;
  onDisk: boolean;
  separateDiskLabel?: string;
}
