import { useId, useState, type ReactNode } from 'react';
import { ChevronDown, Moon } from 'lucide-react';
import type { DirectorMoonPolicy } from '../../api/types';

interface Props {
  name: string;
  filter: string;
  note?: string;
  seconds: number;
  camera: {
    gain: number | null;
    offset: number | null;
    bin: number | null;
    readout_mode: number | null;
    dither_every?: number | null;
    moon?: DirectorMoonPolicy;
    moonlight_limit?: number | null;
  };
  rig?: boolean;
  dirty: boolean;
  fresh?: boolean;
  readOnly: boolean;
  actions: ReactNode;
  conditions: ReactNode;
  children: ReactNode;
}

/** Both template lists share the same comparison columns. The editors stay
 *  with their row, and closing one leaves its draft and save actions intact. */
export default function TemplateRow({ name, filter, note, seconds, camera, rig, dirty, fresh, readOnly, actions, conditions, children }: Props) {
  const [panel, setPanel] = useState<'camera' | 'conditions' | null>(fresh ? 'camera' : null);
  const editing = panel === 'camera';
  const showConditions = panel === 'conditions';
  const id = useId();
  const { gain, offset, bin, readout_mode: mode, dither_every: every, moon } = camera;
  const settings = [gain != null && `Gain ${gain}`, offset != null && `Offset ${offset}`, mode != null && `Readout ${mode}`].filter(Boolean);
  const limit = camera.moonlight_limit != null && `${camera.moonlight_limit}×`;
  const avoidance = moon?.enabled && (moon.moon_down ? 'Down' : `${moon.separation_degrees}°`);
  const moonText = [avoidance, limit].filter(Boolean).join(', ') || 'Off';
  const label = name || 'template';
  return <li className={`template-row${dirty ? ' is-dirty' : ''}`}>
    <div className="template-summary">
      <div><strong>{name || 'New template'}</strong>{note && <small>{note}</small>}</div>
      <div>{filter || '—'} · {Number.isFinite(seconds) ? `${seconds} s` : '—'}
        <small>{every == null || every < 0 ? 'Default dither' : every === 0 ? 'Dither off' : every === 1 ? 'Dither every frame' : `Dither every ${every} frames`}</small>
      </div>
      <div>{bin ?? 1}×{bin ?? 1}<small>{settings.join(' · ') || 'Camera defaults'}</small></div>
      <div className="template-actions">
        <button type="button" className="template-toggle" aria-expanded={editing} aria-controls={id}
          aria-label={`${readOnly ? 'View' : 'Edit'} ${label}`} onClick={() => setPanel(editing ? null : 'camera')}>
          {readOnly ? 'View' : 'Edit'} <ChevronDown className="template-chevron" size={14} />
        </button>
        <button type="button" className="template-toggle" aria-label={`Moon${rig ? ' and twilight' : ''} settings for ${label}`}
          aria-expanded={showConditions} aria-controls={`${id}-conditions`} onClick={() => setPanel(showConditions ? null : 'conditions')}>
          <Moon size={14} />{rig ? 'Moon and twilight' : `Moon · ${moonText}`}
        </button>
        {actions}
      </div>
    </div>
    <div id={id} hidden={!editing}>{editing && children}</div>
    <div id={`${id}-conditions`} hidden={!showConditions}>{showConditions && conditions}</div>
  </li>;
}
