export function MirrorPanel() {
  return (
    <section className="panel mirror-panel" aria-label="设备镜像">
      <div className="mirror-toolbar">
        <div>
          <h2>实时镜像</h2>
          <p>连续、跟手、无明显卡顿</p>
        </div>
        <div className="mirror-stats" aria-label="诊断状态">
          <span>源 FPS：未测</span>
          <span>解码：未测</span>
          <span>输入：未就绪</span>
        </div>
      </div>

      <div className="mirror-stage">
        <div className="mirror-frame">
          <div className="mirror-grid" aria-hidden="true" />
          <div className="mirror-empty">
            <span className="mirror-empty-icon" aria-hidden="true" />
            <strong>未连接真实设备</strong>
            <p>当前骨架未执行设备发现、ADB 连接或 scrcpy 媒体链路。</p>
          </div>
        </div>
      </div>

      <div className="floating-controls" aria-label="设备控制">
        <button type="button" disabled>返回</button>
        <button type="button" disabled>主页</button>
        <button type="button" disabled>最近</button>
        <span className="control-divider" />
        <button type="button" disabled>截图</button>
        <button type="button" disabled>录制</button>
        <button type="button" disabled>键盘</button>
      </div>
    </section>
  );
}
