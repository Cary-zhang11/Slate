export function McpPanel() {
  return (
    <div className="feature-list">
      <div className="feature-row">
        <div>
          <strong>本地 MCP 服务关闭</strong>
          <p>开启前需有会话授权与工具白名单。</p>
        </div>
        <button className="ghost-button" type="button" disabled>开启</button>
      </div>
      <div className="feature-note">transport、工具调用与审计尚未实现；不会在页面暴露令牌。</div>
    </div>
  );
}
