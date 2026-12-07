import { useEffect, useState, type FormEvent } from "react";
import { getVideoProfile, saveVideoProfile, type VideoProfile } from "../../hooks/useMedia";

const fields = [
  { key: "maxSize", id: "dc-video-max-size", label: "长边（px）", min: 0, max: 4096, step: 1 },
  { key: "maxFps", id: "dc-video-max-fps", label: "帧率上限（FPS）", min: 0, max: 240, step: "any" },
  { key: "bitRate", id: "dc-video-bit-rate", label: "码率（Mbps）", min: 1, max: 100, step: "any" }
] as const;

type Draft = Record<keyof VideoProfile, string>;
const toDraft = ({ maxSize, maxFps, bitRate }: VideoProfile): Draft => ({
  maxSize: String(maxSize), maxFps: String(maxFps), bitRate: String(bitRate / 1_000_000)
});

export function MirrorVideoSettings() {
  const [saved, setSaved] = useState<Draft | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [warning, setWarning] = useState("");
  const [notice, setNotice] = useState("");

  useEffect(() => {
    let cancelled = false;
    void getVideoProfile().then(profile => {
      if (cancelled) return;
      const initial = toDraft(profile);
      setSaved(profile.persisted ? initial : null);
      setDraft(initial);
      setWarning(profile.warning ?? "");
    }, reason => {
      if (!cancelled) setError(`读取画质设置失败：${String(reason)}`);
    });
    return () => { cancelled = true; };
  }, []);

  const changed = draft !== null && (saved === null || fields.some(({ key }) => draft[key] !== saved[key]));
  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!draft || !changed || busy) return;
    setError("");
    setNotice("");
    const profile: VideoProfile = {
      maxSize: Number(draft.maxSize), maxFps: Number(draft.maxFps), bitRate: Math.round(Number(draft.bitRate) * 1_000_000)
    };
    if (profile.maxSize !== 0 && profile.maxSize < 256) {
      setError("长边须为 256–4096 px，或 0（不限）。");
      return;
    }
    setBusy(true);
    try {
      await saveVideoProfile(profile);
      const next = toDraft(profile);
      setSaved(next);
      setDraft(next);
      setWarning("");
      setNotice("已保存，下次启动投屏时生效。");
    } catch (reason) {
      setError(`保存失败：${String(reason)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <h3 id="dc-video-profile-title">投屏画质</h3>
      <form className="dc-group dc-video-profile" aria-labelledby="dc-video-profile-title" onSubmit={event => void save(event)}>
        {draft && fields.map(({ key, id, label, ...limits }) => (
          <div className="dc-row" key={key}>
            <label htmlFor={id}>{label}</label>
            <input
              id={id}
              type="number"
              {...limits}
              required
              disabled={busy}
              value={draft[key]}
              onChange={event => {
                setDraft({ ...draft, [key]: event.target.value });
                setNotice("");
                setError("");
              }}
            />
          </div>
        ))}
        {draft && (
          <div className="dc-row">
            <span className="dc-hint">长边或帧率填 0 为不限。</span>
            <button type="submit" className="dc-small-button primary" disabled={busy || !changed}>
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
