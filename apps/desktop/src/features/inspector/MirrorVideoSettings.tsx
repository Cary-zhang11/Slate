import { useCallback, useEffect, useLayoutEffect, useRef, useState, type Dispatch, type FormEvent, type SetStateAction } from "react";
import { Icon } from "../../components/Icon";
import { getVideoProfile, saveVideoProfile, type VideoProfile, type VideoProfileScope, type VideoProfileView } from "../../hooks/useMedia";

type VideoField = {
  key: keyof VideoProfile;
  id: string;
  name: string;
  unit: string;
  min: number;
  max: number;
  minWhenLimited?: number;
  step: 1 | "any";
  description: string;
  recommendation: string;
};

const fields: readonly VideoField[] = [
  {
    key: "maxSize", id: "dc-video-max-size", name: "长边", unit: "px", min: 0, max: 4096,
    minWhenLimited: 256, step: 1, description: "控制画面长边像素上限。提高上限通常更容易看清小字。",
    recommendation: "1280–1600 px；经常看小字可选 1600。"
  },
  {
    key: "maxFps", id: "dc-video-max-fps", name: "帧率上限", unit: "FPS", min: 0, max: 240,
    step: "any", description: "控制每秒最多传多少帧。实际帧率不一定达到上限。",
    recommendation: "60–90 FPS；想让滑动更流畅可试 90。"
  },
  {
    key: "bitRate", id: "dc-video-bit-rate", name: "码率", unit: "Mbps", min: 1, max: 100,
    step: "any", description: "影响每秒的视频数据量。提高码率可减少运动画面的糊块，但更占带宽。",
    recommendation: "12–20 Mbps；1600 px 可先用 16 Mbps。"
  }
];
const emulatorRecommendations: Record<keyof VideoProfile, string> = {
  maxSize: "先用 960 px；若已流畅、还想看清小字，再试 1280。",
  maxFps: "先用 60 FPS；若仍不稳，可对比 30 或 45 FPS。",
  bitRate: "先用 8 Mbps；可在 5–10 Mbps 之间对比。"
};

type Draft = Record<keyof VideoProfile, string>;
const toDraft = ({ maxSize, maxFps, bitRate }: VideoProfile): Draft => ({
  maxSize: String(maxSize), maxFps: String(maxFps), bitRate: String(bitRate / 1_000_000)
});

export function formatVideoProfile(profile: VideoProfile | null | undefined): string {
  if (!profile) return "未知";
  const { maxSize, maxFps, bitRate } = profile;
  return `${maxSize === 0 ? "长边不限" : `${maxSize} px`} · ${maxFps === 0 ? "帧率不限" : `${maxFps} FPS`} · ${bitRate / 1_000_000} Mbps`;
}

// Match the Rust profile limits. Check Mbps before rounding it to bits per second.
function isValidDraftValue(field: VideoField, raw: string): boolean {
  const value = Number(raw);
  return raw.trim() !== "" && Number.isFinite(value) && value >= field.min && value <= field.max
    && (field.minWhenLimited === undefined || value === 0 || value >= field.minWhenLimited)
    && (field.step !== 1 || Number.isInteger(value));
}

function allowedRange({ min, max, minWhenLimited, step, unit }: VideoField): string {
  const range = `${minWhenLimited ?? min}–${max} ${unit}${step === 1 ? "（整数）" : ""}`;
  if (minWhenLimited !== undefined) return `${range}，或 0（不限）`;
  return min === 0 ? `${range}（0 为不限）` : range;
}

type ActiveHelp = VideoField["key"] | null;

function VideoSettingHelp({ field, visible, setHelp }: {
  field: VideoField;
  visible: boolean;
  setHelp: Dispatch<SetStateAction<ActiveHelp>>;
}) {
  const hovered = useRef(false);
  const tipRef = useRef<HTMLSpanElement>(null);
  const tipId = `${field.id}-help`;
  const close = useCallback(() => setHelp(current => current === field.key ? null : current), [field.key, setHelp]);

  useLayoutEffect(() => {
    const tip = tipRef.current;
    const anchor = tip?.parentElement;
    const pane = tip?.closest(".dc-pane");
    if (!visible || !tip || !anchor || !pane) return;
    const place = () => {
      const bounds = anchor.getBoundingClientRect();
      const clip = pane.getBoundingClientRect();
      const below = clip.bottom - bounds.bottom;
      const above = bounds.top - clip.top;
      tip.dataset.side = below < tip.getBoundingClientRect().height && above > below ? "above" : "below";
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(tip);
    observer.observe(pane);
    pane.addEventListener("scroll", place, { passive: true });
    window.addEventListener("resize", place);
    return () => {
      observer.disconnect();
      pane.removeEventListener("scroll", place);
      window.removeEventListener("resize", place);
    };
  }, [visible]);

  useEffect(() => {
    if (!visible) return;
    const dismiss = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("keydown", dismiss);
    return () => window.removeEventListener("keydown", dismiss);
  }, [close, visible]);

  return (
    <span
      className="dc-video-help"
      onPointerEnter={() => { hovered.current = true; setHelp(field.key); }}
      onPointerLeave={event => {
        hovered.current = false;
        if (!event.currentTarget.contains(document.activeElement)) close();
      }}
    >
      <button
        type="button"
        className="dc-video-help-trigger"
        aria-label={`${field.name}说明`}
        aria-describedby={tipId}
        onFocus={() => setHelp(field.key)}
        onBlur={() => { if (!hovered.current) close(); }}
        onMouseDown={event => event.preventDefault()}
      >
        <Icon name="info" size={15} />
      </button>
      <span className="dc-video-help-tip" id={tipId} role="tooltip" ref={tipRef} hidden={!visible}>
        <span>{field.description}</span>
        <span><strong>建议：</strong>{field.recommendation}</span>
        <span><strong>允许：</strong>{allowedRange(field)}</span>
      </span>
    </span>
  );
}

export function MirrorVideoSettings({ scope, active, selected }: {
  scope: VideoProfileScope;
  active: boolean;
  selected: boolean;
}) {
  const [nextProfile, setNextProfile] = useState<VideoProfileView | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [activeHelp, setHelp] = useState<ActiveHelp>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [warning, setWarning] = useState("");
  const [notice, setNotice] = useState("");

  useEffect(() => {
    if (!active || !selected) setHelp(null);
  }, [active, selected]);

  useEffect(() => {
    let cancelled = false;
    void getVideoProfile(scope).then(profile => {
      if (cancelled) return;
      setNextProfile(profile);
      setDraft(toDraft(profile));
      setWarning(profile.warning ?? "");
    }, reason => {
      if (!cancelled) setError(`读取画质设置失败：${String(reason)}`);
    });
    return () => { cancelled = true; };
  }, [scope]);

  const saved = nextProfile?.persisted ? toDraft(nextProfile) : null;
  const changed = draft !== null && (saved === null || fields.some(({ key }) => draft[key] !== saved[key]));
  const entries = draft ? fields.map(field => ({
    field,
    invalid: !isValidDraftValue(field, draft[field.key])
  })) : [];
  const hasInvalidField = entries.some(({ invalid }) => invalid);

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!draft || !changed || busy || hasInvalidField) return;
    setError("");
    setNotice("");
    const profile: VideoProfile = {
      maxSize: Number(draft.maxSize), maxFps: Number(draft.maxFps), bitRate: Math.round(Number(draft.bitRate) * 1_000_000)
    };
    setBusy(true);
    try {
      await saveVideoProfile(scope, profile);
      setNextProfile({ ...profile, persisted: true });
      setDraft(toDraft(profile));
      setWarning("");
      setNotice("已保存，下次启动投屏时生效。");
    } catch (reason) {
      setError(`保存失败：${String(reason)}`);
    } finally {
      setBusy(false);
    }
  };

  if (!selected) return null;

  return (
    <>
      <h3 id="dc-video-profile-title" className="dc-video-profile-title">
        <span>投屏画质</span>
        <span className="dc-video-profile-scope">{scope === "emulator" ? "模拟器" : "真机"}</span>
      </h3>
      <form className="dc-group dc-video-profile" aria-labelledby="dc-video-profile-title" onSubmit={event => void save(event)}>
        {draft && entries.map(({ field, invalid }) => {
          const { key, id, name, unit, min, max, step } = field;
          const errorId = `${id}-error`;
          return (
            <div className="dc-row dc-video-field" key={key}>
              <div className="dc-video-field-controls">
                <label htmlFor={id}>{name}（{unit}）</label>
                <input
                  id={id}
                  type="number"
                  min={min}
                  max={max}
                  step={step}
                  required
                  disabled={busy}
                  aria-invalid={invalid || undefined}
                  aria-describedby={invalid ? errorId : undefined}
                  value={draft[key]}
                  onChange={event => {
                    const { value } = event.currentTarget;
                    setDraft(current => current && { ...current, [key]: value });
                    setNotice("");
                    setError("");
                  }}
                />
                <VideoSettingHelp
                  field={scope === "emulator" ? { ...field, recommendation: emulatorRecommendations[key] } : field}
                  visible={active && activeHelp === key}
                  setHelp={setHelp}
                />
              </div>
              <span className="dc-video-field-error" id={errorId} aria-live="polite">
                {invalid ? `请输入 ${allowedRange(field)}。` : ""}
              </span>
            </div>
          );
        })}
        <div className="dc-row">
          <span>下次投屏画质</span>
          <span className="dc-value">
            {formatVideoProfile(nextProfile)}{nextProfile && !nextProfile.persisted ? (warning ? "（备用值）" : "（默认）") : ""}
          </span>
        </div>
        {draft && (
          <div className="dc-row">
            <span className="dc-hint">长边或帧率填 0 为不限。</span>
            <button type="submit" className="dc-small-button primary" disabled={busy || !changed || hasInvalidField}>
              {busy ? "保存中…" : "保存画质"}
            </button>
          </div>
        )}
        <div className="dc-row dc-video-profile-note">
          {error || warning ? <span role="alert">{error || `${warning} · 已显示备用值，可重新保存。`}</span> : (
            <span role="status" className="dc-hint">
              {notice || (draft ? "原生和 Web 共用；仅在下次启动投屏时生效。" : "正在读取画质设置…")}
            </span>
          )}
        </div>
      </form>
    </>
  );
}
