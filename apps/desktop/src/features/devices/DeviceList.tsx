export function DeviceList() {
  return (
    <aside className="panel device-panel" aria-label="设备列表">
      <div className="panel-heading">
        <h2>设备</h2>
        <button className="ghost-button" type="button" disabled>刷新</button>
      </div>

      <div className="device-placeholder">
        <span className="device-glyph" aria-hidden="true">ADB</span>
        <div>
          <strong>等待设备接入</strong>
          <p>此卡片仅作界面占位，不代表已发现设备。</p>
        </div>
      </div>

      <div className="device-groups">
        <span className="section-label">Windows · Android</span>
        <span className="section-label">macOS · iOS</span>
        <span className="section-label">模拟器</span>
      </div>
    </aside>
  );
}
