import {
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type PointerEvent as ReactPointerEvent
} from "react";
import { DEVICES, type ConsoleAction, type ConsoleState } from "../../consoleState";
import {
  createNativeSurface,
  destroyNativeSurface,
  GATE_DEVICE_SERIAL,
  getFallbackReason,
  nativeKey,
  nativeReleaseInputs,
  nativeText,
  nativeTouch,
  NATIVE_SCRCPY_SERVER,
  resizeNativeSurface,
  setRendererMode,
  startNativeScrcpy,
  stopNativeScrcpy
} from "../../hooks/useMedia";
import {
  attachNativeVideo,
  type NativeVideoSession,
  type NativeVideoStats
} from "../../hooks/useNativeVideo";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
}

export function MirrorPanel({ state, dispatch }: Props) {
  const device = DEVICES[state.deviceKey];
  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const screenRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const detachVideoRef = useRef<(() => void) | null>(null);
  const [embedded, setEmbedded] = useState(false);
  const [videoSession, setVideoSession] = useState<NativeVideoSession | null>(null);
  const [videoStats, setVideoStats] = useState<NativeVideoStats | null>(null);
  const [textInputOpen, setTextInputOpen] = useState(false);
  const [textInput, setTextInput] = useState("");

  const embedRealDevice = async () => {
    const canvas = canvasRef.current;
    if (!canvas) {
      feedback("未找到视频画布，无法启动真机视频");
      return;
    }
    detachVideoRef.current?.();
    detachVideoRef.current = null;
    setVideoSession(null);
    setVideoStats(null);

    const rect = screenRef.current?.getBoundingClientRect();
    let stream = null;
    let renderer = "原生";
    let fallbackReason = "";

    await setRendererMode("nativePrimary");
    if (rect && rect.width > 0 && rect.height > 0) {
      const x = Math.round(rect.left);
      const y = Math.round(rect.top);
      const width = Math.round(rect.width);
      const height = Math.round(rect.height);
      const surface = await createNativeSurface(x, y, width, height);
      if (surface) {
        await resizeNativeSurface(x, y, width, height);
        stream = await startNativeScrcpy(GATE_DEVICE_SERIAL, NATIVE_SCRCPY_SERVER);
      } else {
        fallbackReason = (await getFallbackReason()) || "native surface creation failed";
      }
    } else {
      fallbackReason = "native surface rect unavailable";
    }

    if (!stream) {
      renderer = "WebCodecs 回退";
      if (!fallbackReason) {
        fallbackReason = (await getFallbackReason()) || "native stream failed";
      }
      await setRendererMode("webCodecsFallback");
      await destroyNativeSurface();
      try {
        detachVideoRef.current = await attachNativeVideo(canvas, {
          onSession: (session) => setVideoSession(session),
          onStats: (stats) => setVideoStats(stats)
        });
      } catch (error) {
        feedback(`WebCodecs 初始化失败 · ${fallbackReason} · ${String(error)}`);
        return;
      }
      stream = await startNativeScrcpy(GATE_DEVICE_SERIAL, NATIVE_SCRCPY_SERVER);
    }

    if (!stream) {
      detachVideoRef.current?.();
      detachVideoRef.current = null;
      feedback(`H.264 视频流启动失败 · ${fallbackReason} · 请检查 ADB 与 scrcpy server`);
      return;
    }
    setEmbedded(true);
    feedback(
      `${renderer}真机视频已启动 · ${fallbackReason ? `原生失败原因：${fallbackReason} · ` : ""}${stream.scid} · 主机端口 ${stream.port}`
    );
  };

  const stopRealDevice = async () => {
    detachVideoRef.current?.();
    detachVideoRef.current = null;
    const streamStopped = await stopNativeScrcpy();
    const stopped = await destroyNativeSurface();
    setEmbedded(false);
    setVideoSession(null);
    setVideoStats(null);
    feedback(
      streamStopped && stopped
        ? "原生视频流与 surface 已停止"
        : "原生视频状态已清理"
    );
  };

  const nativePoint = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const width = videoSession?.width ?? videoStats?.width ?? 1080;
    const height = videoSession?.height ?? videoStats?.height ?? 2340;
    const rect = event.currentTarget.getBoundingClientRect();
    const x = Math.max(0, Math.min(width, ((event.clientX - rect.left) / rect.width) * width));
    const y = Math.max(0, Math.min(height, ((event.clientY - rect.top) / rect.height) * height));
    return { x: Math.round(x), y: Math.round(y) };
  };

  const sendTouch = async (action: "down" | "move" | "up", event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!embedded) return;
    event.preventDefault();
    const point = nativePoint(event);
    const ok = await nativeTouch(action, point.x, point.y, 0);
    if (!ok) feedback("设备触摸注入失败");
  };

  const tapKey = async (keycode: number, label: string) => {
    if (!embedded) {
      feedback("请先启动真机视频");
      return;
    }
    const down = await nativeKey("down", keycode);
    const up = await nativeKey("up", keycode);
    feedback(down && up ? `${label} 已注入` : `${label} 注入失败`);
  };

  const submitText = async () => {
    if (!embedded) {
      feedback("请先启动真机视频");
      return;
    }
    const value = textInput.trim();
    if (!value) {
      feedback("请输入要注入的文本");
      return;
    }
    const ok = await nativeText(value);
    feedback(ok ? `文本已注入 · ${value}` : "文本注入失败");
    if (ok) {
      setTextInput("");
      setTextInputOpen(false);
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "F9" || embedded) return;
      event.preventDefault();
      void embedRealDevice();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  useEffect(() => {
    const releaseInputs = () => {
      if (!embedded) return;
      void nativeReleaseInputs().then((count) => {
        if (count > 0) feedback("输入已释放 · 视频继续");
      });
    };
    const onVisibilityChange = () => {
      if (document.hidden) releaseInputs();
    };
    window.addEventListener("blur", releaseInputs);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", releaseInputs);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [embedded]);

  useEffect(() => {
    if (!embedded) return;
    const rect = screenRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return;
    void resizeNativeSurface(
      Math.round(rect.left),
      Math.round(rect.top),
      Math.round(rect.width),
      Math.round(rect.height)
    );
  }, [embedded, state.zoom, state.rotated]);

  useEffect(() => () => detachVideoRef.current?.(), []);

  const pill = (label: string, action: () => void, className = "") => (
    <button type="button" className={className} onClick={action}>{label}</button>
  );

  return (
    <main className="dc-center">
      <header className="dc-center-head">
        <div>
          <h2>{device.name}</h2>
          <small>{device.os} · {device.transport} · 演示设备</small>
        </div>
        <div className="dc-head-actions">
          <button type="button" className="dc-round" aria-label="显示或隐藏设备列表" title="设备列表" onClick={() => dispatch({ type: "toggle-side" })}>◧</button>
          <button type="button" className="dc-round" aria-label="显示或隐藏 Inspector" title="Inspector" onClick={() => dispatch({ type: "toggle-inspector" })}>◨</button>
        </div>
      </header>

      <div className="dc-mirror-space">
        <div
          className={state.rotated ? "dc-phone landscape" : "dc-phone"}
          style={{ width: `${Math.round(213 * state.zoom)}px` }}
          aria-label="示例设备画面"
        >
          <div className="dc-screen" ref={screenRef}>
            <canvas
              ref={canvasRef}
              width={1080}
              height={2340}
              style={{
                display: embedded ? "block" : "none",
                position: "absolute",
                inset: 0,
                width: "100%",
                height: "100%",
                zIndex: 8,
                background: "#000",
                pointerEvents: embedded ? "auto" : "none",
                touchAction: "none"
              }}
              onPointerDown={(event) => {
                event.currentTarget.setPointerCapture(event.pointerId);
                void sendTouch("down", event);
              }}
              onPointerMove={(event) => {
                if (event.buttons !== 1) return;
                void sendTouch("move", event);
              }}
              onPointerUp={(event) => {
                void sendTouch("up", event);
                event.currentTarget.releasePointerCapture(event.pointerId);
              }}
              onPointerCancel={(event) => {
                void sendTouch("up", event);
              }}
            />
            {videoStats && (
              <div
                style={{
                  position: "absolute",
                  left: 6,
                  top: 6,
                  zIndex: 9,
                  maxWidth: "calc(100% - 12px)",
                  padding: "3px 6px",
                  borderRadius: 6,
                  background: "rgba(0, 0, 0, 0.68)",
                  color: "#fff",
                  fontSize: 10,
                  lineHeight: 1.4,
                  pointerEvents: "none",
                  whiteSpace: "nowrap"
                }}
              >
                {videoStats.width}x{videoStats.height} · 包 {videoStats.packets} · 发 {videoStats.emitted} · 丢 {videoStats.dropped}
              </div>
            )}
            <div className="dc-phone-status"><span>9:41</span><span>5G</span></div>
            <div className="dc-island" />
            <div className="dc-mobile-content">
              <div className="dc-mobile-heading" style={{ fontSize: `${Math.round(12 * state.scale / 100)}px` }}>
                <span>{state.appName}</span>
                <small>演示应用</small>
              </div>
              <div className="dc-mobile-search">搜索生活好物</div>
              <div className="dc-mobile-hero">
                <span className="dc-plant" aria-hidden="true" />
                <strong>让生活慢一点</strong>
                <small>简约日常 · 春日新选</small>
              </div>
              <div className="dc-mobile-categories">
                <span>日用</span><span>家居</span><span>自然</span><span>好物</span>
              </div>
              <div className="dc-mobile-heading" style={{ fontSize: `${Math.round(12 * state.scale / 100)}px` }}>
                <span>为你精选</span><small>查看更多</small>
              </div>
              <div className="dc-products">
                <div><div className="dc-product-photo" /><small>天然帆布收纳包</small><b>¥ 89</b></div>
                <div><div className="dc-product-photo mug" /><small>日常陶瓷马克杯</small><b>¥ 49</b></div>
              </div>
              <div className="dc-mobile-bottom"><span>首页</span><span>分类</span><span>收藏</span><span>我的</span></div>
            </div>
          </div>
        </div>

        <div className="dc-zoom">
          {pill(embedded ? "停" : "真", embedded ? stopRealDevice : embedRealDevice, "dc-zoom-button")}
          {pill("键", () => setTextInputOpen((open) => !open), "dc-zoom-button")}
          {pill("+", () => dispatch({ type: "zoom", value: "in" }), "dc-zoom-button")}
          {pill("适", () => dispatch({ type: "zoom", value: "fit" }), "dc-zoom-button")}
          {pill("−", () => dispatch({ type: "zoom", value: "out" }), "dc-zoom-button")}
        </div>

        {textInputOpen && (
          <div
            style={{
              position: "absolute",
              left: "50%",
              bottom: 64,
              transform: "translateX(-50%)",
              zIndex: 20,
              display: "flex",
              gap: 6,
              alignItems: "center",
              padding: 8,
              borderRadius: 10,
              background: "rgba(18, 18, 20, 0.94)",
              boxShadow: "0 8px 24px rgba(0,0,0,0.28)"
            }}
          >
            <input
              aria-label="注入到真机的文本"
              value={textInput}
              autoFocus
              onChange={(event) => setTextInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") void submitText();
                if (event.key === "Escape") setTextInputOpen(false);
              }}
              style={{
                width: 220,
                padding: "6px 8px",
                border: "1px solid rgba(255,255,255,0.18)",
                borderRadius: 6,
                background: "#232326",
                color: "#fff",
                outline: "none"
              }}
            />
            <button type="button" onClick={() => void submitText()}>注入</button>
            <button type="button" onClick={() => setTextInputOpen(false)}>关闭</button>
          </div>
        )}
      </div>

      <footer className="dc-bottom">
        <span className="dc-pill dc-live">
          <i className="dc-led" aria-hidden="true" />
          <span data-live>{state.recording ? "REC" : "Live"}</span>
        </span>
        <div className="dc-pill">
          {pill("返回", () => void tapKey(4, "返回键"))}
          {pill("主页", () => void tapKey(3, "主页键"))}
          {pill("最近", () => void tapKey(187, "最近任务键"))}
        </div>
        <div className="dc-pill">
          {pill("截图", () => dispatch({ type: "capture" }))}
          {pill("录制", () => dispatch({ type: "record" }), state.recording ? "recording" : "")}
        </div>
        <div className="dc-pill">
          {pill("旋转", () => dispatch({ type: "rotate" }))}
          {pill("MCP", () => dispatch({ type: "tab", value: "mcp" }))}
        </div>
      </footer>
    </main>
  );
}
