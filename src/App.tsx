import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { MouseEvent } from "react";
import { api, errorText } from "./api";
import { ENV_COLOR, loadPolicy } from "./policy";
import { LOCALES, useI18n } from "./i18n";
import { quoteIdent } from "./types";
import type { ConnectionConfig, Selection } from "./types";
import About from "./components/About";
import ConnectionForm from "./components/ConnectionForm";
import PolicySettings from "./components/PolicySettings";
import QueryLogPanel from "./components/QueryLogPanel";
import type { QueryLogEntry } from "./components/QueryLogPanel";
import QueryPad from "./components/QueryPad";
import Sidebar from "./components/Sidebar";
import TableView from "./components/TableView";
import TitleBar, { EDGE, ResizeHandles } from "./components/TitleBar";
import UsersDialog from "./components/UsersDialog";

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

// クエリ履歴は直近この件数まで保持する（okzMongo と同じ）
const QUERY_LOG_MAX = 500;

// テーブルのタブの中の表示（データ／クエリ）
type SubTab = "data" | "query";

// DB の SQL タブは table が null。識別子中の記号も区別する。
const tabKey = (s: Selection) => JSON.stringify([s.connectionId, s.database, s.table]);

type FormState = { initial: ConnectionConfig | null } | null;

export default function App() {
  const { t, tpl, locale, setLocale } = useI18n();
  const [showLangPicker, setShowLangPicker] = useState(false);
  const [connections, setConnections] = useState<ConnectionConfig[]>([]);
  const [connectedIds, setConnectedIds] = useState<Set<string>>(new Set());
  // サイドバーで選んでいる位置（ハイライト用）
  const [selection, setSelection] = useState<Selection | null>(null);
  // 開いているテーブルのタブ。切り替えても閉じるまで状態（読込済みのページ・入力）を保持する
  const [openTabs, setOpenTabs] = useState<Selection[]>([]);
  const [selectedKey, setActiveKey] = useState<string | null>(null);
  const activeTab = openTabs.find((tab) => tabKey(tab) === selectedKey) ?? openTabs[0] ?? null;
  const activeKey = activeTab ? tabKey(activeTab) : null;
  // タブごとの表示（データ／クエリ）。既定はデータ
  const [subTabs, setSubTabs] = useState<Record<string, SubTab>>({});
  const [queryLog, setQueryLog] = useState<QueryLogEntry[]>([]);
  const [showQueryLog, setShowQueryLog] = useState(false);
  const [form, setForm] = useState<FormState>(null);
  const [showAbout, setShowAbout] = useState(false);
  const [showPolicy, setShowPolicy] = useState(false);
  const [showUsers, setShowUsers] = useState(false);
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
      setNotice(tpl(t.app.listFailed, { error: errorText(e) }));
    }
  }, []);

  useEffect(() => {
    void reload();
    void loadPolicy();
  }, [reload]);

  const markConnected = (id: string) => setConnectedIds((s) => new Set(s).add(id));

  const markDisconnected = (id: string) => {
    setConnectedIds((s) => {
      const next = new Set(s);
      next.delete(id);
      return next;
    });

    setOpenTabs((tabs) => tabs.filter((tab) => tab.connectionId !== id));
    setSelection((s) => s?.connectionId === id ? null : s);
  };

  // 接続を削除したら、その接続のタブも閉じる
  async function removeConnection(c: ConnectionConfig) {
    try {
      await api.removeConnection(c.id);
      markDisconnected(c.id);
      setNotice(tpl(t.app.removed, { name: c.name }));
      await reload();
    } catch (e) {
      setNotice(tpl(t.app.removeFailed, { error: errorText(e) }));
    }
  }

  // 接続を複製する（okzMongo と同じく、名前に「のコピー」を付けて新しい接続として保存する）
  async function duplicateConnection(c: ConnectionConfig) {
    try {
      await api.saveConnection({ ...c, id: "", name: `${c.name}${t.sidebar.copySuffix}` });
      await reload();
    } catch (e) {
      setNotice(errorText(e));
    }
  }

  // テーブルを開く。既に開いていれば切り替えるだけ
  const openTab = (s: Selection) => {
    const key = tabKey(s);
    setOpenTabs((prev) => (prev.some((t) => tabKey(t) === key) ? prev : [...prev, s]));
    setActiveKey(key);
  };

  const closeTab = (key: string) => {
    const idx = openTabs.findIndex((t) => tabKey(t) === key);
    const next = openTabs.filter((t) => tabKey(t) !== key);
    setOpenTabs((tabs) => tabs.filter((tab) => tabKey(tab) !== key));
    if (key === activeKey) {
      // 閉じたタブの右隣（無ければ左隣）をアクティブにする
      const neighbor = next[idx] ?? next[idx - 1];
      setActiveKey(neighbor ? tabKey(neighbor) : null);
    }
  };

  const activeSub: SubTab = (activeKey && subTabs[activeKey]) || "data";
  const setActiveSub = (v: SubTab) => {
    if (activeKey) setSubTabs((prev) => ({ ...prev, [activeKey]: v }));
  };
  const connectionNameOf = (id: string) => connections.find((c) => c.id === id)?.name ?? id;
  const activeConn = activeTab ? connections.find((c) => c.id === activeTab.connectionId) : null;
  const selectedConnection = connections.find((c) => c.id === selection?.connectionId);

  return (
    <div className="app-root">
      <TitleBar
        onOpenSettings={() => setShowPolicy(true)}
        onOpenAbout={() => setShowAbout(true)}
        onOpenUsers={() => setShowUsers(true)}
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
              <span data-tauri-drag-region>{activeTab.table ?? t.query.subQuery}</span>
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
              if (s.table !== null) openTab(s);
            }}
            onOpenQuery={(s) => {
              setSelection(s);
              openTab(s);
            }}
            onDuplicate={(c) => void duplicateConnection(c)}
            onTableDropped={(s) => closeTab(tabKey(s))}
            onNotice={(text) => setNotice(text)}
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
                    title={`${connName} ▸ ${tab.database} ▸ ${tab.table ?? t.query.subQuery}`}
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
                    <span>{`${tab.database} ▸ ${tab.table ?? t.query.subQuery}`}</span>
                    <button
                      title={t.app.closeTab}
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
              {/* テーブルのときだけデータ／クエリを切り替える */}
              {activeTab.table !== null && <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  borderBottom: "1px solid var(--border)",
                  background: "var(--bg2)",
                  flexShrink: 0,
                }}
              >
                {(["data", "query"] as const).map((v) => {
                  const isOn = activeSub === v;
                  return (
                    <button
                      key={v}
                      onClick={() => setActiveSub(v)}
                      style={{
                        fontSize: 13,
                        padding: "8px 18px",
                        border: "none",
                        borderRadius: 0,
                        borderBottom: isOn ? "2px solid var(--accent)" : "2px solid transparent",
                        background: "none",
                        color: isOn ? "var(--accent)" : "var(--text-muted)",
                      }}
                    >
                      {v === "data" ? t.query.subData : t.query.subQuery}
                    </button>
                  );
                })}
              </div>}

              {/* 開いている全タブを常時マウントし、非表示にするだけにする（読込済みデータや入力内容を保持） */}
              <div style={{ flex: 1, overflow: "hidden", display: "flex", flexDirection: "column", minHeight: 0, paddingRight: EDGE }}>
                {openTabs.map((tab) => {
                  const key = tabKey(tab);
                  const isActive = key === activeKey;
                  const sub = tab.table === null ? "query" : subTabs[key] ?? "data";
                  const tabConn = connections.find((c) => c.id === tab.connectionId);
                  const env = tabConn?.environment ?? "development";
                  const kind = tabConn?.kind ?? "mariadb";
                  const pane = (show: boolean): React.CSSProperties => ({
                    display: isActive && show ? "flex" : "none",
                    flex: 1,
                    flexDirection: "column",
                    overflow: "hidden",
                    minHeight: 0,
                  });
                  return (
                    <Fragment key={key}>
                      {tab.table !== null && <div style={pane(sub === "data")}>
                        <TableView
                          connectionId={tab.connectionId}
                          environment={env}
                          database={tab.database ?? ""}
                          table={tab.table}
                          kind={kind}
                        />
                      </div>}
                      <div style={pane(sub === "query")}>
                        <QueryPad
                          connectionId={tab.connectionId}
                          database={tab.database ?? ""}
                          environment={env}
                          kind={kind}
                          initialQuery={tab.table === null ? "" : `SELECT * FROM ${quoteIdent(kind, tab.database ?? "")}.${quoteIdent(kind, tab.table)} LIMIT 100;`}
                          onLog={(entry) => setQueryLog((prev) => [...prev, entry].slice(-QUERY_LOG_MAX))}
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
                ? t.app.emptyNoConn
                : selectedConnection
                  ? t.app.emptySelectTable
                  : t.app.emptySelectConn}
            </div>
          )}
        </div>
      </div>

      {showQueryLog && (
        <QueryLogPanel
          entries={queryLog}
          connectionName={connectionNameOf}
          onClear={() => setQueryLog([])}
          onClose={() => setShowQueryLog(false)}
        />
      )}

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
          {notice || (activeTab ? `${activeConn?.name ?? ""} ▸ ${activeTab.database} ▸ ${activeTab.table}` : t.app.notConnected)}
        </span>
        <button
          onClick={() => setShowQueryLog((v) => !v)}
          style={{
            background: "none",
            border: "none",
            cursor: "pointer",
            fontSize: 11,
            padding: "0 6px",
            color: showQueryLog ? "var(--accent)" : "var(--text-muted)",
          }}
        >
          {tpl(t.query.logButton, { n: queryLog.length })}
        </button>
        {/* 言語（okzMongo と同じく下の帯の左端） */}
        <div style={{ position: "relative" }}>
          <button
            onClick={() => setShowLangPicker((v) => !v)}
            title={t.titlebar.language}
            style={{ background: "none", border: "none", cursor: "pointer", fontSize: 14, padding: "0 4px", color: "var(--text-muted)", lineHeight: 1 }}
          >
            🌐
          </button>
          {showLangPicker && (
            <>
              <div onClick={() => setShowLangPicker(false)} style={{ position: "fixed", inset: 0, zIndex: 99 }} />
              <div
                style={{
                  position: "absolute",
                  bottom: 28,
                  left: 0,
                  background: "var(--bg2)",
                  border: "1px solid var(--border)",
                  borderRadius: 6,
                  overflow: "hidden",
                  zIndex: 100,
                  minWidth: 160,
                  boxShadow: "0 4px 12px rgba(0,0,0,0.3)",
                }}
              >
                {LOCALES.map((l) => (
                  <button
                    key={l.value}
                    onClick={() => {
                      setLocale(l.value);
                      setShowLangPicker(false);
                    }}
                    style={{
                      display: "block",
                      width: "100%",
                      textAlign: "left",
                      padding: "6px 16px",
                      background: l.value === locale ? "var(--accent)" : "none",
                      color: l.value === locale ? "var(--bg3)" : "var(--text)",
                      border: "none",
                      cursor: "pointer",
                      fontSize: 13,
                    }}
                  >
                    {l.label}
                  </button>
                ))}
              </div>
            </>
          )}
        </div>
        <span style={{ flex: 1 }} />
        <span>{tpl(t.app.connectedCount, { n: connectedIds.size })}</span>
      </div>

      {form && (
        <ConnectionForm
          initial={form.initial}
          onClose={() => setForm(null)}
          onSaved={(saved) => {
            // 保存時に Rust 側がプールとトンネルを閉じるため、接続状態も外す
            markDisconnected(saved.id);
            setForm(null);
            setNotice(tpl(t.app.saved, { name: saved.name }));
            void reload();
          }}
        />
      )}
      {showAbout && <About onClose={() => setShowAbout(false)} />}
      {showPolicy && <PolicySettings onClose={() => setShowPolicy(false)} />}
      {showUsers && (
        <UsersDialog
          connected={connections.filter((c) => connectedIds.has(c.id))}
          initialConnectionId={selection?.connectionId ?? activeTab?.connectionId ?? null}
          onClose={() => setShowUsers(false)}
        />
      )}
      <ResizeHandles />
    </div>
  );
}
