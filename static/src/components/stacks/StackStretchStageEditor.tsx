import type {
  StackStretchColorStrategy,
  StackStretchModel,
  StackStretchRequest,
} from '../../api/types';
import {
  defaultStretchModel,
  isLayeredStretch,
  stretchModelLabels,
  type StretchModelType,
} from './stackStretchModels';

function NumberField({
  controlLabel, label, value, onChange, min, max, step = 'any', disabled,
}: {
  controlLabel: string;
  label: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number | 'any';
  disabled?: boolean;
}) {
  return (
    <label className="stack-stretch-field">
      <span>{label}</span>
      <input
        type="number"
        aria-label={`${controlLabel} ${label}`}
        value={value}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        onChange={(event) => onChange(event.target.valueAsNumber)}
      />
    </label>
  );
}

function CheckField({
  controlLabel, label, checked, onChange, disabled,
}: {
  controlLabel: string;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <label className="stack-stretch-field stack-stretch-check">
      <span>{label}</span>
      <input
        type="checkbox"
        aria-label={`${controlLabel} ${label}`}
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
    </label>
  );
}

export default function StackStretchStageEditor({
  label, channels, request, disabled = false, onChange,
}: {
  label: string;
  channels: 1 | 3;
  request: StackStretchRequest;
  disabled?: boolean;
  onChange: (request: StackStretchRequest) => void;
}) {
  const model = request.model;
  const updateModel = (change: Partial<StackStretchModel>) =>
    onChange({ ...request, model: { ...model, ...change } as StackStretchModel });
  const updateStrategy = (color_strategy: StackStretchColorStrategy) =>
    onChange({ ...request, color_strategy });

  return (
    <div className="stack-stretch-fields">
      <label className="stack-stretch-field stack-stretch-model">
        <span>Model</span>
        <select
          aria-label={`${label} stretch model`}
          value={model.type}
          disabled={disabled}
          onChange={(event) => {
            const type = event.target.value as StretchModelType;
            // A layered stretch carries colour by luminance itself, so it
            // takes no color strategy and refuses unlinked channels.
            onChange({
              ...request,
              model: defaultStretchModel(type),
              color_strategy: isLayeredStretch(type) ? 'linked' : request.color_strategy,
            });
          }}
        >
          {Object.entries(stretchModelLabels).map(([value, optionLabel]) => (
            <option key={value} value={value}>{optionLabel}</option>
          ))}
        </select>
      </label>
      {channels === 3 && !isLayeredStretch(model.type) && (
        <label className="stack-stretch-field stack-stretch-strategy">
          <span>Color</span>
          <select
            aria-label={`${label} stretch color strategy`}
            value={request.color_strategy}
            disabled={disabled}
            onChange={(event) => updateStrategy(event.target.value as StackStretchColorStrategy)}
          >
            <option value="linked">Linked</option>
            <option value="luminance-preserving">Preserve luminance color</option>
            <option value="unlinked">Unlinked channels</option>
          </select>
        </label>
      )}
      {model.type === 'linear' && <>
        <NumberField controlLabel={label} label="Black" value={model.black} disabled={disabled}
          onChange={(black) => updateModel({ black })} />
        <NumberField controlLabel={label} label="White" value={model.white} disabled={disabled}
          onChange={(white) => updateModel({ white })} />
      </>}
      {model.type === 'asinh' && <>
        <NumberField controlLabel={label} label="Black" value={model.black} disabled={disabled}
          onChange={(black) => updateModel({ black })} />
        <NumberField controlLabel={label} label="White" value={model.white} disabled={disabled}
          onChange={(white) => updateModel({ white })} />
        <NumberField controlLabel={label} label="Strength" value={model.strength} min={0.01}
          step={0.5} disabled={disabled} onChange={(strength) => updateModel({ strength })} />
      </>}
      {model.type === 'percentile-asinh' && <>
        <NumberField controlLabel={label} label="Black percentile" value={model.black_percentile}
          min={0} max={0.999} step={0.001} disabled={disabled}
          onChange={(black_percentile) => updateModel({ black_percentile })} />
        <NumberField controlLabel={label} label="White percentile" value={model.white_percentile}
          min={0.001} max={1} step={0.001} disabled={disabled}
          onChange={(white_percentile) => updateModel({ white_percentile })} />
        <NumberField controlLabel={label} label="Strength" value={model.strength} min={0.01}
          step={0.5} disabled={disabled} onChange={(strength) => updateModel({ strength })} />
      </>}
      {model.type === 'mtf' && <>
        <NumberField controlLabel={label} label="Shadows" value={model.shadows} disabled={disabled}
          onChange={(shadows) => updateModel({ shadows })} />
        <NumberField controlLabel={label} label="Midtone" value={model.midtone} min={0.001}
          max={0.999} step={0.01} disabled={disabled}
          onChange={(midtone) => updateModel({ midtone })} />
        <NumberField controlLabel={label} label="Highlights" value={model.highlights}
          disabled={disabled} onChange={(highlights) => updateModel({ highlights })} />
      </>}
      {model.type === 'ghs' && <>
        <NumberField controlLabel={label} label="Stretch factor" value={model.stretch_factor}
          min={0} max={20} step={0.25} disabled={disabled}
          onChange={(stretch_factor) => updateModel({ stretch_factor })} />
        <NumberField controlLabel={label} label="Local intensity" value={model.local_intensity}
          min={-5} max={15} step={0.25} disabled={disabled}
          onChange={(local_intensity) => updateModel({ local_intensity })} />
        <NumberField controlLabel={label} label="Symmetry" value={model.symmetry_point}
          min={0} max={1} step={0.01} disabled={disabled}
          onChange={(symmetry_point) => updateModel({ symmetry_point })} />
        <NumberField controlLabel={label} label="Protect shadows" value={model.protect_shadows}
          min={0} max={model.symmetry_point} step={0.01} disabled={disabled}
          onChange={(protect_shadows) => updateModel({ protect_shadows })} />
        <NumberField controlLabel={label} label="Protect highlights" value={model.protect_highlights}
          min={model.symmetry_point} max={1} step={0.01} disabled={disabled}
          onChange={(protect_highlights) => updateModel({ protect_highlights })} />
        <NumberField controlLabel={label} label="Black" value={model.black} disabled={disabled}
          onChange={(black) => updateModel({ black })} />
        <NumberField controlLabel={label} label="White" value={model.white} disabled={disabled}
          onChange={(white) => updateModel({ white })} />
      </>}
      {model.type === 'median-anchor' && <>
        <NumberField controlLabel={label} label="Target median" value={model.target_median}
          min={0.001} max={0.999} step={0.01} disabled={disabled}
          onChange={(target_median) => updateModel({ target_median })} />
        <CheckField controlLabel={label} label="Clip black" checked={model.black_point_sigma !== null}
          disabled={disabled}
          onChange={(clip) => updateModel({ black_point_sigma: clip ? 2.7 : null })} />
        {model.black_point_sigma !== null && (
          <NumberField controlLabel={label} label="Black point σ" value={model.black_point_sigma}
            min={0.1} step={0.1} disabled={disabled}
            onChange={(black_point_sigma) => updateModel({ black_point_sigma })} />
        )}
        <NumberField controlLabel={label} label="Curves boost" value={model.curves_boost}
          min={0} max={0.9} step={0.05} disabled={disabled}
          onChange={(curves_boost) => updateModel({ curves_boost })} />
        <NumberField controlLabel={label} label="Highlight compression" value={model.hdr_amount}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(hdr_amount) => updateModel({ hdr_amount })} />
        {model.hdr_amount > 0 && (
          <NumberField controlLabel={label} label="Knee" value={model.hdr_knee}
            min={0.01} max={0.99} step={0.01} disabled={disabled}
            onChange={(hdr_knee) => updateModel({ hdr_knee })} />
        )}
        <CheckField controlLabel={label} label="Normalize" checked={model.normalize}
          disabled={disabled} onChange={(normalize) => updateModel({ normalize })} />
      </>}
      {model.type === 'layered' && <>
        <NumberField controlLabel={label} label="Target background" value={model.target_background}
          min={0.001} max={0.999} step={0.01} disabled={disabled}
          onChange={(target_background) => updateModel({ target_background })} />
        <NumberField controlLabel={label} label="Aggressiveness" value={model.aggressiveness}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(aggressiveness) => updateModel({ aggressiveness })} />
        <NumberField controlLabel={label} label="Faint light" value={model.faint_light ?? 0}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(faint_light) => updateModel({ faint_light })} />
        <NumberField controlLabel={label} label="Dynamic range compression"
          value={model.dynamic_range_compression} min={0} max={1} step={0.05} disabled={disabled}
          onChange={(dynamic_range_compression) => updateModel({ dynamic_range_compression })} />
        <NumberField controlLabel={label} label="Contrast recovery" value={model.contrast_recovery}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(contrast_recovery) => updateModel({ contrast_recovery })} />
        {model.contrast_recovery > 0 && (
          <NumberField controlLabel={label} label="Scale (px)" value={model.scale_separation}
            min={8} max={1024} step={8} disabled={disabled}
            onChange={(scale_separation) => updateModel({ scale_separation })} />
        )}
        {channels === 3 && <>
          <NumberField controlLabel={label} label="Saturation" value={model.saturation_amount}
            min={0} max={1} step={0.05} disabled={disabled}
            onChange={(saturation_amount) => updateModel({ saturation_amount })} />
          {model.saturation_amount > 0 && <>
            <NumberField controlLabel={label} label="Saturation boost" value={model.saturation_boost}
              min={0} max={1} step={0.05} disabled={disabled}
              onChange={(saturation_boost) => updateModel({ saturation_boost })} />
            <CheckField controlLabel={label} label="Lightness mask" checked={model.lightness_mask}
              disabled={disabled} onChange={(lightness_mask) => updateModel({ lightness_mask })} />
          </>}
        </>}
      </>}
      {model.type === 'layered-hdr' && <>
        <NumberField controlLabel={label} label="Background" value={model.target_background}
          min={0.05} max={0.5} step={0.01} disabled={disabled}
          onChange={(target_background) => updateModel({ target_background })} />
        <NumberField controlLabel={label} label="Black point" value={model.aggressiveness}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(aggressiveness) => updateModel({ aggressiveness })} />
        <NumberField controlLabel={label} label="Faint light" value={model.faint_light ?? 0}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(faint_light) => updateModel({ faint_light })} />
        <NumberField controlLabel={label} label="Contrast" value={model.contrast_recovery}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(contrast_recovery) => updateModel({ contrast_recovery })} />
        <NumberField controlLabel={label} label="Knee" value={model.knee}
          min={0.5} max={0.95} step={0.01} disabled={disabled}
          onChange={(knee) => updateModel({ knee })} />
        <NumberField controlLabel={label} label="Core compression" value={model.core_compression}
          min={0} max={1} step={0.05} disabled={disabled}
          onChange={(core_compression) => updateModel({ core_compression })} />
        <NumberField controlLabel={label} label="Core from, σ" value={model.core_threshold}
          min={10} max={500} step={5} disabled={disabled}
          onChange={(core_threshold) => updateModel({ core_threshold })} />
        <NumberField controlLabel={label} label="Core size, px" value={model.core_scale}
          min={2} max={64} step={1} disabled={disabled}
          onChange={(core_scale) => updateModel({ core_scale })} />
        <NumberField controlLabel={label} label="Sky floor" value={model.sky_floor}
          min={0} max={0.5} step={0.01} disabled={disabled}
          onChange={(sky_floor) => updateModel({ sky_floor })} />
        <p className="stack-stretch-note stack-stretch-help">
          <strong>Background</strong> is the brightness the sky's median is stretched to.{' '}
          <strong>Black point</strong> sets how close to the sky the black point is: 6 robust
          sigmas below the sky's median at 0, and 1.5 at 1.{' '}
          <strong>Faint light</strong> brings out faint light where nebulosity or a galaxy fills the
          frame; 0 turns it off.{' '}
          <strong>Contrast</strong> keeps more local contrast on bright structure.{' '}
          <strong>Knee</strong> is the brightness above which the curve rolls off toward white.{' '}
          <strong>Core compression</strong> lowers the broad brightness of a bright core, such as
          a galaxy's center, and keeps the detail in it; 0 compresses nothing.{' '}
          <strong>Core from, σ</strong> is how far above the sky the compression starts, in
          robust sigmas of the sky's noise.{' '}
          <strong>Core size, px</strong> is the size of the structure that is compressed: about
          a third of the bright object's radius.{' '}
          <strong>Sky floor</strong> is the stretched level drawn as black; 0 keeps every level.
          Color follows luminance, so this stretch has no Color choice. PSF Guard's previews
          are SDR, so the brightest structure rolls off to white here. PSF Studio draws the
          same stretch above SDR white when the picture's HDR is on.
        </p>
      </>}
      {model.type === 'auto-mtf' && <>
        <NumberField controlLabel={label} label="Target median" value={model.target_median}
          min={0.001} max={0.999} step={0.01} disabled={disabled}
          onChange={(target_median) => updateModel({ target_median })} />
        <NumberField controlLabel={label} label="Shadows clip" value={model.shadows_clip}
          max={0} step={0.1} disabled={disabled}
          onChange={(shadows_clip) => updateModel({ shadows_clip })} />
      </>}
    </div>
  );
}
