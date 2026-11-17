import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { MouseEvent } from "react";
import { api, errorText } from "./api";
import { ENV_COLOR } from "./policy";
import type { ConnectionConfig, Selection } from "./types";
import About from "./components/About";
import ConnectionForm from "./components/ConnectionForm";
import PolicySettings from "./components/PolicySettings";
import Sidebar from "./components/Sidebar";
import TableView from "./components/TableView";
import TitleBar, { EDGE, ResizeHandles } from "./components/TitleBar";

// サイドバーの幅（220〜600px）。localStorage に保存する（okzMongo と同じ作り）
const SIDEBAR_MIN = 220;
const SIDEBAR_MAX = 600;
const SIDEBAR_DEFAULT = 260;
const SIDEBAR_KEY = "okzrdb-sidebar-width";

function loadSidebarWidth(): number {
  try {
    const saved = Number(localStorage.getItem(SIDEBAR_KEY));
    if (saved >= SIDEBAR_MIN && saved <= SIDEBAR_MAX) return saved;
  } catch {
    // localStorage が使えない環境では既定値
  }
  return SIDEBAR_DEFAULT;
}

// 右端の縦スクロールバーは掴みしろ（EDGE px）の下に隠れるので、内容の右側を EDGE 分空ける

// 開いているタブはテーブル単位。タブの識別子
const tabKey = (s: Selection) => `${s.connectionId}::${s.database ?? ""}::${s.table ?? ""}`;

type FormState = { initial: ConnectionConfig | null } | null;

export default function App() {
  const [connections, setConnections] = useState<ConnectionConfig[]>([]);
  const [connectedIds, setConnectedIds] = useState<Set<string>>(new Set());
  // サイドバーで選んでいる位置（ハイライト用）
  const [selection, setSelection] = useState<Selection | null>(null);
  // 開いているテーブルのタブ。切り替えても閉じるまで状態（読込済みのページ・入力）を保持する
  const [openTabs, setOpenTabs] = useState<Selection[]>([]);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [form, setForm] = useState<FormState>(null);
  const [showAbout, setShowAbout] = useState(false);
  const [showPolicy, setShowPolicy] = useState(false);
  const [notice, setNotice] = useState("");
  const [sidebarWidth, setSidebarWidth] = useState(loadSidebarWidth);

  const sidebarRef = useRef<HTMLDivElement>(null);
  const draggingSidebar = useRef(false);
  const widthRef = useRef(sidebarWidth);
  widthRef.current = sidebarWidth;

  // サイドバー幅の変更（区切り線のドラッグ）
  useEffect(() => {
    const onMove = (e: globalThis.MouseEvent) => {
      if (!draggingSidebar.current || !sidebarRef.current) return;
      const left = sidebarRef.current.getBoundingClientRect().left;
      setSidebarWidth(Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, e.clientX - left)));
    };
    const onUp = () => {
      if (!draggingSidebar.current) return;
      draggingSidebar.current = false;
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      try {
        localStorage.setItem(SIDEBAR_KEY, String(widthRef.current));
      } catch {
        // 保存できなくても表示は変えない
      }
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, []);

  const startSidebarDrag = (e: MouseEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    draggingSidebar.current = true;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
  };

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

  const markConnected = (id: string) => setConnectedIds((s) => new Set(s).add(id));

  const markDisconnected = (id: string) =>
    setConnectedIds((s) => {
      const next = new Set(s);
      next.delete(id);
      return next;
    });

  // 接続を削除したら、その接続のタブも閉じる
  async function removeConnection(c: ConnectionConfig) {
    try {
      await api.removeConnection(c.id);
      markDisconnected(c.id);
      setSelection((s) => (s?.connectionId === c.id ? null : s));
      setOpenTabs((tabs) => tabs.filter((t) => t.connectionId !== c.id));
      setActiveKey((k) => (k && k.startsWith(`${c.id}::`) ? null : k));
      setNotice(`「${c.name}」を削除しました`);
      await reload();
    } catch (e) {
      setNotice(`削除に失敗しました: ${errorText(e)}`);
    }
  }

  // テーブルを開く。既に開いていれば切り替えるだけ
  const openTable = (s: Selection) => {
    const key = tabKey(s);
    setOpenTabs((prev) => (prev.some((t) => tabKey(t) === key) ? prev : [...prev, s]));
    setActiveKey(key);
  };

  const closeTab = (key: string) => {
    const idx = openTabs.findIndex((t) => tabKey(t) === key);
    const next = openTabs.filter((t) => tabKey(t) !== key);
    setOpenTabs(next);
    if (key === activeKey) {
      // 閉じたタブの右隣（無ければ左隣）をアクティブにする
      const neighbor = next[idx] ?? next[idx - 1];
      setActiveKey(neighbor ? tabKey(neighbor) : null);
    }
  };

  const activeTab = openTabs.find((t) => tabKey(t) === activeKey) ?? null;
  const activeConn = activeTab ? connections.find((c) => c.id === activeTab.connectionId) : null;
  const selectedConnection = connections.find((c) => c.id === selection?.connectionId);

  return (
    <div className="app-root">
      <TitleBar
        onOpenSettings={() => setShowPolicy(true)}
        onOpenAbout={() => setShowAbout(true)}
        breadcrumb={
          activeTab &&
          activeConn && (
            <>
              <span data-tauri-drag-region style={{ color: "var(--green)" }}>
                {activeConn.name}
              </span>
              <span data-tauri-drag-region className="titlebar-sep">
                ▸
              </span>
              <span data-tauri-drag-region style={{ color: "var(--yellow)" }}>
                {activeTab.database}
              </span>
              <span data-tauri-drag-region className="titlebar-sep">
                ▸
              </span>
              <span data-tauri-drag-region>{activeTab.table}</span>
            </>
          )
        }
      />

      {/* ボディ：サイドバーとメイン */}
      <div style={{ flex: 1, display: "flex", overflow: "hidden", minHeight: 0 }}>
        <div
          ref={sidebarRef}
          style={{
            width: sidebarWidth,
            borderRight: "1px solid var(--border)",
            background: "var(--bg2)",
            flexShrink: 0,
            display: "flex",
            flexDirection: "column",
            overflow: "hidden",
          }}
        >
          <Sidebar
            connections={connections}
            connectedIds={connectedIds}
            selection={selection}
            onAdd={() => setForm({ initial: null })}
            onEdit={(c) => setForm({ initial: c })}
            onRemove={(c) => void removeConnection(c)}
            onConnected={markConnected}
            onDisconnected={markDisconnected}
            onSelect={(s) => {
              setSelection(s);
              if (s.table !== null) openTable(s);
            }}
          />
        </div>

        {/* サイドバー幅の区切り線（ドラッグで幅を変える） */}
        <div onMouseDown={startSidebarDrag} style={{ width: 5, cursor: "col-resize", flexShrink: 0 }} />

        {/* メイン：上端の帯で接続の環境を色で示す */}
        <div
          style={{
            flex: 1,
            minWidth: 0,
            display: "flex",
            flexDirection: "column",
            overflow: "hidden",
            borderTop: `4px solid ${activeConn ? ENV_COLOR[activeConn.environment] : "transparent"}`,
          }}
        >
          {openTabs.length > 0 && (
            <div
              style={{
                display: "flex",
                background: "var(--bg3)",
                borderBottom: "1px solid var(--border)",
                flexShrink: 0,
                overflowX: "auto",
              }}
            >
              {openTabs.map((tab) => {
                const key = tabKey(tab);
                const isActive = key === activeKey;
                const connName = connections.find((c) => c.id === tab.connectionId)?.name ?? "";
                return (
                  <div
                    key={key}
                    title={`${connName} ▸ ${tab.database} ▸ ${tab.table}`}
                    onClick={() => setActiveKey(key)}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 6,
                      padding: "0 6px 0 12px",
                      fontSize: 12,
                      whiteSpace: "nowrap",
                      cursor: "pointer",
                      background: isActive ? "var(--bg2)" : "transparent",
                      color: isActive ? "var(--text)" : "var(--text-muted)",
                      borderRight: "1px solid var(--border)",
                      borderTop: isActive ? "2px solid var(--accent)" : "2px solid transparent",
                    }}
                  >
                    <span>{`${tab.database} ▸ ${tab.table}`}</span>
                    <button
                      title="閉じる"
                      onClick={(e) => {
                        e.stopPropagation();
                        closeTab(key);
                      }}
                      style={{ border: "none", background: "none", padding: "0 4px", color: "inherit", fontSize: 14 }}
                    >
                      ×
                    </button>
                  </div>
                );
              })}
            </div>
          )}

          {activeTab ? (
            <>
              {/* サブタブ（データ／クエリ）。クエリは次の段階で実装 */}
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  borderBottom: "1px solid var(--border)",
                  background: "var(--bg2)",
                  flexShrink: 0,
                }}
              >
                <button
                  style={{
                    fontSize: 13,
                    padding: "8px 18px",
                    border: "none",
                    borderRadius: 0,
                    borderBottom: "2px solid var(--accent)",
                    background: "none",
                    color: "var(--accent)",
                  }}
                >
                  データ
                </button>
                <button
                  disabled
                  title="クエリパッドは次の段階で実装します"
                  style={{
                    fontSize: 13,
                    padding: "8px 18px",
                    border: "none",
                    borderRadius: 0,
                    borderBottom: "2px solid transparent",
                    background: "none",
                    color: "var(--text-muted)",
                  }}
                >
                  クエリ
                </button>
              </div>

              {/* 開いている全タブを常時マウントし、非表示にするだけにする（読込済みデータや入力内容を保持） */}
              {/* 右端は窓の掴みしろ（EDGE px）。縦スクロールバーをその内側に収めるため右を空ける */}
              <div style={{ flex: 1, overflow: "hidden", display: "flex", flexDirection: "column", minHeight: 0, paddingRight: EDGE }}>
                {openTabs.map((tab) => {
                  const key = tabKey(tab);
                  const env = connections.find((c) => c.id === tab.connectionId)?.environment ?? "development";
                  return (
                    <Fragment key={key}>
                      <div
                        style={{
                          display: key === activeKey ? "flex" : "none",
                          flex: 1,
                          flexDirection: "column",
                          overflow: "hidden",
                          minHeight: 0,
                        }}
                      >
                        <TableView
                          connectionId={tab.connectionId}
                          environment={env}
                          database={tab.database ?? ""}
                          table={tab.table ?? ""}
                        />
                      </div>
                    </Fragment>
                  );
                })}
              </div>
            </>
          ) : (
            <div
              style={{
                flex: 1,
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                color: "var(--text-muted)",
                fontSize: 13,
              }}
            >
              {connections.length === 0
                ? "「＋ 追加」から接続先を登録してください"
                : selectedConnection
                  ? "左の一覧からテーブルを選択してください"
                  : "左の一覧から接続先を選択してください"}
            </div>
          )}
        </div>
      </div>

      {/* 下の帯 */}
      <div
        style={{
          background: "var(--bg3)",
          borderTop: "1px solid var(--border)",
          height: 24,
          display: "flex",
          alignItems: "center",
          padding: "0 10px",
          flexShrink: 0,
          fontSize: 11,
          color: "var(--text-muted)",
          gap: 8,
        }}
      >
        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          {notice || (activeTab ? `${activeConn?.name ?? ""} ▸ ${activeTab.database} ▸ ${activeTab.table}` : "未接続")}
        </span>
        <span style={{ flex: 1 }} />
        <span>接続中: {connectedIds.size}</span>
      </div>

      {form && (
        <ConnectionForm
          initial={form.initial}
          onClose={() => setForm(null)}
          onSaved={(saved) => {
            // 保存時に Rust 側がプールとトンネルを閉じるため、接続状態も外す
            markDisconnected(saved.id);
            setForm(null);
            setNotice(`「${saved.name}」を保存しました`);
            void reload();
          }}
        />
      )}
      {showAbout && <About onClose={() => setShowAbout(false)} />}
      {showPolicy && <PolicySettings onClose={() => setShowPolicy(false)} />}
      <ResizeHandles />
    </div>
  );
}
