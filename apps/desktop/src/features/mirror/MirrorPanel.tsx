import { useRef, useState, type Dispatch } from "react";
import { DEVICES, type ConsoleAction, type ConsoleState } from "../../consoleState";
import {
  createNativeSurface,
  destroyNativeSurface
} from "../../hooks/useMedia";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
}

export function MirrorPanel({ state, dispatch }: Props) {
  const device = DEVICES[state.deviceKey];
  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const screenRef = useRef<HTMLDivElement>(null);
  const [embedded, setEmbedded] = useState(false);

  const embedRealDevice = async () => {
    const rect = screenRef.current?.getBoundingClientRect();
    if (!rect) {
      feedback("未找到预览区域，无法创建原生视频 surface");
      return;
    }
    const ratio = window.devicePixelRatio || 1;
    const view = await createNativeSurface(
      Math.round(rect.left * ratio),
      Math.round(rect.top * ratio),
      Math.round(rect.width * ratio),
      Math.round(rect.height * ratio)
    );
    if (!view) {
      feedback("原生视频 surface 创建失败 · 请确认 Tauri 后端");
      return;
    }
    setEmbedded(true);
    feedback(`原生视频 surface 已创建 · HWND ${view.hwnd} · ${view.width}x${view.height}`);
  };

  const stopRealDevice = async () => {
    const stopped = await destroyNativeSurface();
    setEmbedded(false);
    feedback(stopped ? "原生视频 surface 已销毁" : "没有正在运行的原生视频 surface");
  };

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
          {pill("键", () => feedback("键盘输入入口 · 实际设备版本将支持文本输入与输入法策略"), "dc-zoom-button")}
          {pill("+", () => dispatch({ type: "zoom", value: "in" }), "dc-zoom-button")}
          {pill("适", () => dispatch({ type: "zoom", value: "fit" }), "dc-zoom-button")}
          {pill("−", () => dispatch({ type: "zoom", value: "out" }), "dc-zoom-button")}
        </div>
      </div>

      <footer className="dc-bottom">
        <span className="dc-pill dc-live">
          <i className="dc-led" aria-hidden="true" />
          <span data-live>{state.recording ? "REC" : "Live"}</span>
        </span>
        <div className="dc-pill">
          {pill("返回", () => feedback("已演示返回键"))}
          {pill("主页", () => feedback("已演示主页键"))}
          {pill("最近", () => feedback("已演示最近任务"))}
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
