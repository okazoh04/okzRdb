import { useCallback, useEffect, useState } from "react";
import type { MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errorText } from "./api";
import type { ConnectionConfig, Selection } from "./types";
import ConnectionForm from "./components/ConnectionForm";
import Sidebar from "./components/Sidebar";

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

type FormState = { initial: ConnectionConfig | null } | null;

export default function App() {
  const [connections, setConnections] = useState<ConnectionConfig[]>([]);
  const [connectedIds, setConnectedIds] = useState<Set<string>>(new Set());
  const [selection, setSelection] = useState<Selection | null>(null);
  const [form, setForm] = useState<FormState>(null);
  const [notice, setNotice] = useState("");

  const reload = useCallback(async () => {
    try {
      setConnections(await api.listConnections());
    } catch (e) {
      setNotice(`接続一覧の読み込みに失敗しました: ${errorText(e)}`);
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const markConnected = (id: string) =>
    setConnectedIds((s) => new Set(s).add(id));

  const markDisconnected = (id: string) =>
    setConnectedIds((s) => {
      const next = new Set(s);
      next.delete(id);
      return next;
    });

  async function removeConnection(c: ConnectionConfig) {
    try {
      await api.removeConnection(c.id);
      markDisconnected(c.id);
      setSelection((s) => (s?.connectionId === c.id ? null : s));
      setNotice(`「${c.name}」を削除しました`);
      await reload();
    } catch (e) {
      setNotice(`削除に失敗しました: ${errorText(e)}`);
    }
  }

  // 選択中の場所（接続・DB・テーブル）を表示用の文字列にする
  const selectedConnection = connections.find((c) => c.id === selection?.connectionId);
  const pathText = selection
    ? [selectedConnection?.name, selection.database, selection.table].filter(Boolean).join(" › ")
    : "";

  return (
    <div className="app-root">
      {Object.entries(RESIZE_EDGES).map(([edge, dir]) => (
        <div key={edge} className={`resize-edge ${edge}`} onMouseDown={startResize(dir)} />
      ))}
      <TitleBar />
      <div className="body">
        <aside className="sidebar">
          <Sidebar
            connections={connections}
            connectedIds={connectedIds}
            selection={selection}
            onAdd={() => setForm({ initial: null })}
            onEdit={(c) => setForm({ initial: c })}
            onRemove={(c) => void removeConnection(c)}
            onConnected={markConnected}
            onDisconnected={markDisconnected}
            onSelect={setSelection}
          />
        </aside>
        <main className="main">
          {selection?.table ? (
            <div className="pane-info">
              <h2>{selection.table}</h2>
              <p>
                {selection.database} のテーブル。データの表示は次の段階で実装します。
              </p>
            </div>
          ) : selection?.database ? (
            <div className="pane-info">
              <h2>{selection.database}</h2>
              <p>データベースを選択しました。テーブルを選んでください。</p>
            </div>
          ) : selectedConnection ? (
            <div className="pane-info">
              <h2>{selectedConnection.name}</h2>
              <p>
                {selectedConnection.username}@{selectedConnection.host}:{selectedConnection.port}
              </p>
            </div>
          ) : (
            <div className="empty-hint">
              {connections.length === 0
                ? "「＋ 追加」から接続先を登録してください"
                : "左の一覧から接続先を選択してください"}
            </div>
          )}
        </main>
      </div>
      <div className="statusbar">
        <span>{notice || pathText || "未接続"}</span>
        <span className="spacer" />
        <span>接続中: {connectedIds.size}</span>
      </div>

      {form && (
        <ConnectionForm
          initial={form.initial}
          onClose={() => setForm(null)}
          onSaved={(saved) => {
            // 保存時に Rust 側がプールを閉じるため、接続状態も外す
            markDisconnected(saved.id);
            setForm(null);
            setNotice(`「${saved.name}」を保存しました`);
            void reload();
          }}
        />
      )}
    </div>
  );
}
