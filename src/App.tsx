import type { MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

type ResizeDirection = Parameters<ReturnType<typeof getCurrentWindow>["startResizeDragging"]>[0];

// 掴みしろの位置クラス → Tauri の拡大方向
const RESIZE_EDGES: Record<string, ResizeDirection> = {
  n: "North", s: "South", e: "East", w: "West",
  ne: "NorthEast", nw: "NorthWest", se: "SouthEast", sw: "SouthWest",
};

// OS の枠を外した decorations: false の代わりに、自前の掴みしろで窓の大きさを変える
function startResize(dir: ResizeDirection) {
  return (e: MouseEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    void getCurrentWindow().startResizeDragging(dir);
  };
}

function TitleBar() {
  const win = getCurrentWindow();
  return (
    <div className="titlebar">
      <span className="app-name">okzRdb</span>
      <div className="drag-space" data-tauri-drag-region onDoubleClick={() => void win.toggleMaximize()} />
      <button className="window-btn" title="最小化" onClick={() => void win.minimize()}>
        <svg viewBox="0 0 18 18"><line x1="4" y1="9" x2="14" y2="9" /></svg>
      </button>
      <button className="window-btn" title="最大化" onClick={() => void win.toggleMaximize()}>
        <svg viewBox="0 0 18 18"><rect x="4" y="4" width="10" height="10" rx="1" /></svg>
      </button>
      <button className="window-btn close" title="閉じる" onClick={() => void win.close()}>
        <svg viewBox="0 0 18 18"><line x1="5" y1="5" x2="13" y2="13" /><line x1="13" y1="5" x2="5" y2="13" /></svg>
      </button>
    </div>
  );
}

export default function App() {
  return (
    <div className="app-root">
      {Object.entries(RESIZE_EDGES).map(([edge, dir]) => (
        <div key={edge} className={`resize-edge ${edge}`} onMouseDown={startResize(dir)} />
      ))}
      <TitleBar />
      <div className="body">
        <aside className="sidebar">
          {/* 接続 → データベース → テーブルのツリー（次の実装段階） */}
        </aside>
        <main className="main">
          <div className="empty-hint">左の一覧から接続先を選択してください</div>
        </main>
      </div>
      <div className="statusbar">未接続</div>
    </div>
  );
}
