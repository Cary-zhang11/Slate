import { DeviceList } from "./features/devices/DeviceList";
import { Inspector } from "./features/inspector/Inspector";
import { MirrorPanel } from "./features/mirror/MirrorPanel";

export default function App() {
  return (
    <div className="app-shell">
      <header className="titlebar">
        <div className="titlebar-left">
          <span className="product-mark" aria-hidden="true">DC</span>
          <div>
            <h1>Device Console</h1>
            <p>本地设备控制台</p>
          </div>
        </div>
        <div className="titlebar-status">
          <span className="status-dot" aria-hidden="true" />
          未连接真实设备
        </div>
      </header>

      <main className="workspace">
        <DeviceList />
        <MirrorPanel />
        <Inspector />
      </main>

      <footer className="statusbar">
        <span>阶段：应用骨架</span>
        <span>真实媒体 / 设备 / MCP / 构建：NOT_RUN</span>
      </footer>
    </div>
  );
}
