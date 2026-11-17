import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, errorText } from "../api";
import { ENV_COLOR, envLabel, opLabel, policyLevel } from "../policy";
import { useI18n } from "../i18n";
import type { Messages } from "../i18n";
import type { ConnectionConfig, ObjectCounts, ObjectList, Selection } from "../types";
import ConfirmDialog from "./ConfirmDialog";
import ContextMenu from "./ContextMenu";

type Props = {
  connections: ConnectionConfig[];
  connectedIds: Set<string>;
  selection: Selection | null;
  onAdd: () => void;
  onEdit: (c: ConnectionConfig) => void;
  onRemove: (c: ConnectionConfig) => void;
  onConnected: (id: string) => void;
  onDisconnected: (id: string) => void;
  onSelect: (s: Selection) => void;
  /** 結果を下の帯に出す（ダンプ・リストアの進み具合） */
  onNotice: (text: string, ok: boolean) => void;
};

// 接続 ID と DB 名をつなぐキー。接続 ID は UUID なので "/" を含まない
const dbKey = (connId: string, db: string) => `${connId}/${db}`;
const connOf = (key: string) => key.split("/")[0];

// 簡易：テーブルだけ（件数の表示あり）／詳細：ビュー・ルーチン・トリガー・イベントも出す。表示の好みなので localStorage に保存
type TreeMode = "simple" | "detail";
const MODE_KEY = "okzrdb-tree-mode";

function loadMode(): TreeMode {
  try {
    return localStorage.getItem(MODE_KEY) === "detail" ? "detail" : "simple";
  } catch {
    return "simple";
  }
}

function countsText(c: ObjectCounts | undefined, dict: Messages, tpl: (s: string, v: Record<string, number>) => string): string {
  if (!c) return "";
  const parts: string[] = [];
  if (c.views) parts.push(tpl(dict.sidebar.countViews, { n: c.views }));
  if (c.routines) parts.push(tpl(dict.sidebar.countRoutines, { n: c.routines }));
  if (c.triggers) parts.push(tpl(dict.sidebar.countTriggers, { n: c.triggers }));
  if (c.events) parts.push(tpl(dict.sidebar.countEvents, { n: c.events }));
  return parts.join(" · ");
}

// 詳細モードで、テーブルの下に並べるテーブル以外のオブジェクト（読み取り専用。クリックで定義を表示）
function ObjectGroups({
  list,
  onShow,
  onDrop,
}: {
  list: ObjectList;
  onShow: (kind: string, name: string) => void;
  onDrop: (kind: string, name: string) => void;
}) {
  const { t: dict } = useI18n();
  const groups: { label: string; items: { name: string; kind: string }[] }[] = [
    { label: dict.sidebar.objViews, items: list.views.map((name) => ({ name, kind: "view" })) },
    {
      label: dict.sidebar.objRoutines,
      items: list.routines.map((r) => ({
        name: r.name,
        kind: r.kind === "PROCEDURE" ? "procedure" : "function",
      })),
    },
    { label: dict.sidebar.objTriggers, items: list.triggers.map((name) => ({ name, kind: "trigger" })) },
    { label: dict.sidebar.objEvents, items: list.events.map((name) => ({ name, kind: "event" })) },
  ];
  return (
    <>
      {groups
        .filter((g) => g.items.length > 0)
        .map((g) => (
          <div key={g.label} style={{ marginTop: 4 }}>
            <div style={{ fontSize: 10, color: "var(--text-muted)", padding: "2px 6px" }}>
              {g.label} ({g.items.length})
            </div>
            {g.items.map((it) => (
              <div
                key={`${it.kind}/${it.name}`}
                style={{ display: "flex", alignItems: "center", gap: 4, padding: "2px 6px 2px 6px" }}
              >
                <span
                  onClick={() => onShow(it.kind, it.name)}
                  title={dict.sidebar.showDefTitle}
                  style={{
                    flex: 1,
                    minWidth: 0,
                    cursor: "pointer",
                    fontSize: 12,
                    color: "var(--text-sub)",
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                >
                  {it.name}
                </span>
                <button
                  onClick={() => onDrop(it.kind, it.name)}
                  title={dict.sidebar.dropObjectTitle}
                  style={{ fontSize: 11, padding: "0 5px", background: "none", opacity: 0.6, color: "var(--red)" }}
                >
                  ✕
                </button>
              </div>
            ))}
          </div>
        ))}
    </>
  );
}

// 接続行・DB 行の共通の見た目（okzMongo のサイドバーと同じ）
const iconBtn: React.CSSProperties = { fontSize: 13, padding: "3px 7px", background: "none", flexShrink: 0 };

export default function Sidebar({
  connections,
  connectedIds,
  selection,
  onAdd,
  onEdit,
  onRemove,
  onConnected,
  onDisconnected,
  onSelect,
  onNotice,
}: Props) {
  const { t: dict, tpl } = useI18n();
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [dbs, setDbs] = useState<Record<string, string[]>>({});
  const [dbOpen, setDbOpen] = useState<Record<string, boolean>>({});
  const [tables, setTables] = useState<Record<string, string[]>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [connecting, setConnecting] = useState<string | null>(null);
  const [connMenu, setConnMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  const [confirmRemove, setConfirmRemove] = useState<ConnectionConfig | null>(null);
  const [pendingRestore, setPendingRestore] = useState<{ conn: ConnectionConfig; db: string } | null>(null);
  const [mode, setModeState] = useState<TreeMode>(loadMode);
  const [counts, setCounts] = useState<Record<string, Record<string, ObjectCounts>>>({});
  const [objs, setObjs] = useState<Record<string, ObjectList>>({});
  const [defView, setDefView] = useState<{ title: string; text: string } | null>(null);
  const [pendingDrop, setPendingDrop] = useState<{
    conn: ConnectionConfig;
    db: string;
    kind: string;
    name: string;
  } | null>(null);

  const setMode = (m: TreeMode) => {
    setModeState(m);
    try {
      localStorage.setItem(MODE_KEY, m);
    } catch {
      // 保存できなくても、この回の表示は変わる
    }
  };

  // 切断・保存（プールを閉じる）されたら、その接続の一覧キャッシュを捨てる
  useEffect(() => {
    const keep = (id: string) => connectedIds.has(id);
    setDbs((d) => Object.fromEntries(Object.entries(d).filter(([id]) => keep(id))));
    setDbOpen((d) => Object.fromEntries(Object.entries(d).filter(([k]) => keep(connOf(k)))));
    setTables((t) => Object.fromEntries(Object.entries(t).filter(([k]) => keep(connOf(k)))));
    setObjs((o) => Object.fromEntries(Object.entries(o).filter(([k]) => keep(connOf(k)))));
    setCounts((c) => Object.fromEntries(Object.entries(c).filter(([id]) => keep(id))));
  }, [connectedIds]);

  const setError = (id: string, text: string) => setErrors((e) => ({ ...e, [id]: text }));

  async function loadDatabases(c: ConnectionConfig) {
    setError(c.id, "");
    setConnecting(c.id);
    try {
      if (!connectedIds.has(c.id)) {
        await api.connect(c.id);
        onConnected(c.id);
      }
      const list = await api.listDatabases(c.id);
      setDbs((d) => ({ ...d, [c.id]: list }));
      // 件数は補助の表示。取れなくても接続は続ける
      api
        .countObjects(c.id)
        .then((r) => setCounts((x) => ({ ...x, [c.id]: r })))
        .catch(() => {});
    } catch (e) {
      setError(c.id, errorText(e));
    } finally {
      setConnecting(null);
    }
  }

  async function connect(c: ConnectionConfig) {
    setExpanded((x) => ({ ...x, [c.id]: true }));
    await loadDatabases(c);
  }

  async function disconnect(c: ConnectionConfig) {
    try {
      await api.disconnect(c.id);
    } finally {
      onDisconnected(c.id);
      setExpanded((x) => ({ ...x, [c.id]: false }));
    }
  }

  async function toggleDatabase(connId: string, db: string) {
    const key = dbKey(connId, db);
    onSelect({ connectionId: connId, database: db, table: null });
    if (dbOpen[key]) {
      setDbOpen((x) => ({ ...x, [key]: false }));
      return;
    }
    setDbOpen((x) => ({ ...x, [key]: true }));
    if (!objs[key]) {
      api
        .listObjects(connId, db)
        .then((o) => setObjs((x) => ({ ...x, [key]: o })))
        .catch((e) => setError(connId, errorText(e)));
    }
    if (tables[key]) return;
    try {
      const list = await api.listTables(connId, db);
      setTables((t) => ({ ...t, [key]: list }));
    } catch (e) {
      setError(connId, errorText(e));
    }
  }

  // テーブル以外のオブジェクトの定義を表示する（読み取り専用）
  async function showDefinition(connId: string, db: string, kind: string, name: string) {
    const title = `${db}.${name}`;
    try {
      const text = await api.showDefinition(connId, db, kind, name);
      setDefView({ title, text });
    } catch (e) {
      setDefView({ title, text: tpl(dict.sidebar.readDefFailed, { error: errorText(e) }) });
    }
  }

  // テーブル以外のオブジェクトを削除する。ポリシーの「オブジェクトの削除」で判定する
  function startDropObject(c: ConnectionConfig, db: string, kind: string, name: string) {
    const level = policyLevel(c.environment, "dropObject");
    if (level === "block") {
      onNotice(tpl(dict.policy.blocked, { env: envLabel(c.environment), op: opLabel("dropObject") }), false);
      return;
    }
    const target = { conn: c, db, kind, name };
    if (level === "warn") {
      setPendingDrop(target);
      return;
    }
    void runDropObject(target);
  }

  async function runDropObject(t: { conn: ConnectionConfig; db: string; kind: string; name: string }) {
    const key = dbKey(t.conn.id, t.db);
    try {
      await api.dropObject(t.conn.id, t.db, t.kind, t.name);
      onNotice(tpl(dict.sidebar.dropDone, { db: t.db, name: t.name }), true);
      // 一覧と件数を読み直す
      const [o, cnt] = await Promise.all([
        api.listObjects(t.conn.id, t.db),
        api.countObjects(t.conn.id),
      ]);
      setObjs((x) => ({ ...x, [key]: o }));
      setCounts((x) => ({ ...x, [t.conn.id]: cnt }));
    } catch (e) {
      onNotice(tpl(dict.sidebar.dropFailed, { error: errorText(e) }), false);
    }
  }

  // DB をダンプ（ZIP）に書き出す。読み取りなのでポリシーの対象外
  async function dumpDatabase(c: ConnectionConfig, db: string) {
    const path = await save({ defaultPath: `${db}.zip`, filters: [{ name: "ZIP", extensions: ["zip"] }] });
    if (!path) return;
    onNotice(tpl(dict.sidebar.dumping, { db }), true);
    try {
      const r = await api.dumpDatabase(c.id, db, path);
      onNotice(tpl(dict.sidebar.dumpDone, { tables: r.tables, rows: r.rows }), true);
    } catch (e) {
      onNotice(tpl(dict.sidebar.dumpFailed, { error: errorText(e) }), false);
    }
  }

  // リストアはポリシーの「DB リストア」で判定する。禁止なら実行しない、警告なら確認を出す
  function startRestore(c: ConnectionConfig, db: string) {
    const level = policyLevel(c.environment, "restoreDatabase");
    if (level === "block") {
      onNotice(tpl(dict.policy.blocked, { env: envLabel(c.environment), op: opLabel("restoreDatabase") }), false);
      return;
    }
    if (level === "warn") {
      setPendingRestore({ conn: c, db });
      return;
    }
    void runRestore(c, db);
  }

  async function runRestore(c: ConnectionConfig, db: string) {
    const picked = await open({ multiple: false, filters: [{ name: "ZIP", extensions: ["zip"] }] });
    if (typeof picked !== "string") return;
    onNotice(tpl(dict.sidebar.restoring, { db }), true);
    try {
      const r = await api.restoreDatabase(c.id, db, picked);
      onNotice(tpl(dict.sidebar.restoreDone, { tables: r.tables, rows: r.rows }), true);
      // テーブル一覧を読み直せるように、この DB のキャッシュを捨てる
      setTables((t) => {
        const next = { ...t };
        delete next[dbKey(c.id, db)];
        return next;
      });
    } catch (e) {
      onNotice(tpl(dict.sidebar.restoreFailed, { error: errorText(e) }), false);
    }
  }

  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%", overflow: "hidden" }}>
      {/* ヘッダー */}
      <div
        style={{
          display: "flex",
          alignItems: "center",
          padding: "8px 10px",
          borderBottom: "1px solid var(--border)",
          background: "var(--bg3)",
          flexShrink: 0,
        }}
      >
        <span style={{ color: "var(--accent)", fontWeight: 700, fontSize: 13, flex: 1 }}>{dict.sidebar.connections}</span>
        <button
          onClick={() => setMode(mode === "simple" ? "detail" : "simple")}
          title={dict.sidebar.modeTooltip}
          style={{ fontSize: 11, padding: "4px 8px", marginRight: 6 }}
        >
          {mode === "simple" ? dict.sidebar.modeSimple : dict.sidebar.modeDetail}
        </button>
        <button className="primary" onClick={onAdd} style={{ fontSize: 12, padding: "4px 10px" }}>
          {dict.common.add}
        </button>
      </div>

      {/* ツリー */}
      <div style={{ flex: 1, overflow: "auto" }}>
        {connections.length === 0 && (
          <div style={{ padding: "12px 10px", color: "var(--text-muted)", lineHeight: 1.6, fontSize: 12 }}>
            {dict.sidebar.noConnections}
          </div>
        )}

        {connections.map((c) => {
          const isConnected = connectedIds.has(c.id);
          const isOpen = !!expanded[c.id];
          const dbList = dbs[c.id] ?? [];
          const isConnSelected = selection?.connectionId === c.id && selection.database === null;

          return (
            <div key={c.id}>
              {/* 接続行 */}
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 4,
                  padding: "5px 8px",
                  background: isConnSelected ? "var(--surface)" : "var(--bg2)",
                  borderBottom: "1px solid var(--border)",
                }}
              >
                <span style={{ fontSize: 11, color: isConnected ? "var(--green)" : "var(--text-muted)" }}>
                  {isConnected ? "●" : "○"}
                </span>
                <span
                  onClick={() => {
                    if (isConnected) setExpanded((x) => ({ ...x, [c.id]: !x[c.id] }));
                    onSelect({ connectionId: c.id, database: null, table: null });
                  }}
                  style={{
                    flex: 1,
                    fontSize: 13,
                    fontWeight: 600,
                    color: isConnected ? "var(--text)" : "var(--text-muted)",
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    cursor: "pointer",
                  }}
                >
                  {c.name}
                </span>
                <span
                  style={{
                    fontSize: 9,
                    fontWeight: 700,
                    padding: "1px 5px",
                    borderRadius: 3,
                    color: ENV_COLOR[c.environment],
                    border: `1px solid ${ENV_COLOR[c.environment]}`,
                    flexShrink: 0,
                  }}
                >
                  {envLabel(c.environment)}
                </span>
                {isConnected && (
                  <button
                    onClick={() => void loadDatabases(c)}
                    style={iconBtn}
                    title={dict.sidebar.reloadDbsTitle}
                  >
                    ↻
                  </button>
                )}
                {isConnected ? (
                  <button
                    onClick={() => void disconnect(c)}
                    style={{ fontSize: 12, padding: "4px 10px", color: "var(--red)", flexShrink: 0 }}
                  >
                    {dict.common.disconnect}
                  </button>
                ) : (
                  <button
                    className="primary"
                    onClick={() => void connect(c)}
                    disabled={connecting === c.id}
                    style={{ fontSize: 12, padding: "4px 10px", flexShrink: 0 }}
                  >
                    {connecting === c.id ? dict.common.connecting : dict.common.connect}
                  </button>
                )}
                <button
                  onClick={(e) => {
                    const rect = e.currentTarget.getBoundingClientRect();
                    setConnMenu({ id: c.id, x: rect.right - 150, y: rect.bottom + 2 });
                  }}
                  title={dict.sidebar.moreActions}
                  style={{ fontSize: 12, padding: "4px 9px", flexShrink: 0, lineHeight: 1 }}
                >
                  ⋯
                </button>
              </div>

              {connMenu?.id === c.id && (
                <ContextMenu
                  x={connMenu.x}
                  y={connMenu.y}
                  onClose={() => setConnMenu(null)}
                  items={[
                    { label: dict.sidebar.editConnection, onClick: () => onEdit(c) },
                    { label: dict.sidebar.deleteConnection, onClick: () => setConfirmRemove(c), danger: true },
                  ]}
                />
              )}

              {errors[c.id] && (
                <div
                  style={{ padding: "4px 10px", background: "var(--bg3)", color: "var(--red)", fontSize: 11, wordBreak: "break-all" }}
                >
                  {errors[c.id]}
                </div>
              )}

              {/* DB 一覧（接続中のみ） */}
              {isOpen &&
                isConnected &&
                dbList.map((db) => {
                  const key = dbKey(c.id, db);
                  const open = !!dbOpen[key];
                  const isDbSelected =
                    selection?.connectionId === c.id && selection.database === db && selection.table === null;
                  return (
                    <div key={key}>
                      <div
                        onClick={() => void toggleDatabase(c.id, db)}
                        style={{
                          display: "flex",
                          alignItems: "center",
                          gap: 4,
                          padding: "3px 6px 3px 16px",
                          cursor: "pointer",
                          borderRadius: 3,
                          background: isDbSelected ? "var(--surface2)" : "transparent",
                        }}
                      >
                        <span style={{ fontSize: 12, color: "var(--text-muted)", width: 12 }}>{open ? "▾" : "▸"}</span>
                        <span style={{ color: "var(--yellow)", fontSize: 13, flex: 1 }}>{db}</span>
                        {mode === "simple" && countsText(counts[c.id]?.[db], dict, tpl) && (
                          <span style={{ fontSize: 10, color: "var(--text-muted)", whiteSpace: "nowrap" }}>
                            {countsText(counts[c.id]?.[db], dict, tpl)}
                          </span>
                        )}
                        <button
                          onClick={(e) => {
                            e.stopPropagation();
                            void dumpDatabase(c, db);
                          }}
                          style={{ ...iconBtn, opacity: 0.6 }}
                          title={dict.sidebar.dumpDbTitle}
                        >
                          ⬇
                        </button>
                        <button
                          onClick={(e) => {
                            e.stopPropagation();
                            startRestore(c, db);
                          }}
                          style={{ ...iconBtn, opacity: 0.6 }}
                          title={dict.sidebar.restoreDbTitle}
                        >
                          ⬆
                        </button>
                      </div>

                      {open && (
                        <div style={{ paddingLeft: 28 }}>
                          {mode === "detail" && objs[key] && (
                            <ObjectGroups
                              list={objs[key]}
                              onShow={(kind, name) => void showDefinition(c.id, db, kind, name)}
                              onDrop={(kind, name) => startDropObject(c, db, kind, name)}
                            />
                          )}
                          {(tables[key] ?? []).map((t) => {
                            const isSel =
                              selection?.connectionId === c.id && selection.database === db && selection.table === t;
                            return (
                              <div
                                key={t}
                                onClick={() => onSelect({ connectionId: c.id, database: db, table: t })}
                                style={{
                                  padding: "2px 6px",
                                  cursor: "pointer",
                                  borderRadius: 3,
                                  fontSize: 12,
                                  color: "var(--text)",
                                  overflow: "hidden",
                                  textOverflow: "ellipsis",
                                  whiteSpace: "nowrap",
                                  background: isSel ? "var(--surface2)" : "transparent",
                                }}
                              >
                                {t}
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>
                  );
                })}
            </div>
          );
        })}
      </div>

      {pendingDrop && (
        <ConfirmDialog
          title={opLabel("dropObject")}
          message={tpl(dict.sidebar.dropObjectMessage, { db: pendingDrop.db, name: pendingDrop.name })}
          environment={pendingDrop.conn.environment}
          danger
          onCancel={() => setPendingDrop(null)}
          onConfirm={() => {
            const t = pendingDrop;
            setPendingDrop(null);
            void runDropObject(t);
          }}
        />
      )}

      {defView && (
        <div className="modal-overlay" onClick={() => setDefView(null)}>
          <div className="modal wide" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <span className="modal-title">{defView.title}</span>
              <button onClick={() => setDefView(null)} style={{ fontSize: 12, padding: "4px 9px" }}>
                ✕
              </button>
            </div>
            <pre
              style={{
                whiteSpace: "pre-wrap",
                wordBreak: "break-all",
                fontSize: 12,
                fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
                background: "var(--bg)",
                padding: 10,
                borderRadius: 4,
                maxHeight: "60vh",
                overflow: "auto",
              }}
            >
              {defView.text}
            </pre>
            <div className="modal-actions">
              <span className="spacer" />
              <button onClick={() => void navigator.clipboard.writeText(defView.text)}>{dict.common.copy}</button>
              <button className="primary" onClick={() => setDefView(null)}>
                {dict.common.close}
              </button>
            </div>
          </div>
        </div>
      )}

      {pendingRestore && (
        <ConfirmDialog
          title={dict.sidebar.restoreTitle}
          message={tpl(dict.sidebar.restoreMessage, { db: pendingRestore.db })}
          environment={pendingRestore.conn.environment}
          danger
          onCancel={() => setPendingRestore(null)}
          onConfirm={() => {
            const p = pendingRestore;
            setPendingRestore(null);
            void runRestore(p.conn, p.db);
          }}
        />
      )}

      {confirmRemove && (
        <ConfirmDialog
          title={dict.sidebar.removeTitle}
          message={tpl(dict.sidebar.removeMessage, { name: confirmRemove.name })}
          environment={confirmRemove.environment}
          danger
          onCancel={() => setConfirmRemove(null)}
          onConfirm={() => {
            const c = confirmRemove;
            setConfirmRemove(null);
            onRemove(c);
          }}
        />
      )}
    </div>
  );
}
