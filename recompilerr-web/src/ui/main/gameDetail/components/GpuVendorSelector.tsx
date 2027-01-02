import type { GpuVendor } from '../../../../data/model/GpuVendor';
import type { TargetOsId } from '../../../../data/model/TargetOsId';
import { useI18n } from '../../../../i18n/useI18n';
import { gpuVendorLabelKey } from '../../../../util/gpuVendorLabelKey';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';

const GPU_VENDORS: readonly GpuVendor[] = [
  'nvidia',
  'amd_dedicated',
  'amd_integrated',
  'intel',
];

export function GpuVendorSelector({
  selectedOs,
  selectedGpu,
  onSelectGpu,
}: {
  selectedOs: TargetOsId;
  selectedGpu: GpuVendor;
  onSelectGpu: (gpu: GpuVendor) => void;
}) {
  const { t } = useI18n();
  const isSteamDeck = selectedOs === 'steamdeck';
  const effectiveGpu: GpuVendor = isSteamDeck ? 'amd_integrated' : selectedGpu;

  return (
    <div
      className="segmented segmented--compact"
      role="group"
      aria-label={t('main_game_detail_gpu_vendor_aria')}
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_SELECTOR}
    >
      {GPU_VENDORS.map((vendor) => {
        const disabled = isSteamDeck && vendor !== 'amd_integrated';
        return (
          <button
            key={vendor}
            type="button"
            className="segmented__btn"
            aria-pressed={effectiveGpu === vendor}
            disabled={disabled}
            title={disabled ? t('main_game_detail_gpu_steamdeck_locked') : undefined}
            data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}${vendor}`}
            onClick={() => onSelectGpu(vendor)}
          >
            <span>{t(gpuVendorLabelKey(vendor))}</span>
          </button>
        );
      })}
    </div>
  );
}
