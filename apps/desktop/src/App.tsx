import { useEffect, useState } from "react";
import { DeviceList } from "./features/devices/DeviceList";
import { Inspector } from "./features/inspector/Inspector";
import { MirrorPanel } from "./features/mirror/MirrorPanel";
import { readAppStatus, type AppStatus } from "./hooks/useAppStatus";

const FALLBACK: AppStatus = {
  name: "Device Console",
  phase: "skeleton",
  devicesReady: false
};

export default function App() {
  const [status, setStatus] = useState<AppStatus>(FALLBACK);

  useEffect(() => {
    let cancelled = false;
    readAppStatus().then(value => {
      if (!cancelled) setStatus(value);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="app-shell">
      <header className="titlebar">
        <div className="titlebar-left">
          <span className="product-mark" aria-hidden="true">DC</span>
          <div>
            <h1>{status.name}</h1>
            <p>本地设备控制台</p>
          </div>
        </div>
        <div className="titlebar-status">
          <span className="status-dot" aria-hidden="true" />
          {status.devicesReady ? "设备会话就绪" : "未连接真实设备"}
        </div>
      </header>

      <main className="workspace">
        <DeviceList />
        <MirrorPanel />
        <Inspector />
      </main>

      <footer className="statusbar">
        <span>阶段：{status.phase}</span>
        <span>真实媒体 / 设备 / MCP / 构建：NOT_RUN</span>
      </footer>
    </div>
  );
}
