export function ProjectsPanel() {
  return (
    <div className="feature-list">
      <div className="feature-row">
        <div>
          <strong>尚无受信任项目</strong>
          <p>仅受信任项目可解析 Gradle / Xcode 任务。</p>
        </div>
        <button className="ghost-button" type="button" disabled>添加</button>
      </div>
      <div className="feature-note">路径与产物校验尚未实现；此处不展示本机绝对路径。</div>
    </div>
  );
}
