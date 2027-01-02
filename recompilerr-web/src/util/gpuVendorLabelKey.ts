import type { GpuVendor } from '../data/model/GpuVendor';

/** The i18n key of a GPU vendor label. */
export function gpuVendorLabelKey(vendor: GpuVendor) {
  switch (vendor) {
    case 'nvidia':
      return 'common_gpu_nvidia' as const;
    case 'amd_dedicated':
      return 'common_gpu_amd_dedicated' as const;
    case 'amd_integrated':
      return 'common_gpu_amd_integrated' as const;
    case 'intel':
      return 'common_gpu_intel' as const;
  }
}
