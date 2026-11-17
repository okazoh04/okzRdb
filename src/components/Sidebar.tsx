import { useEffect, useState } from "react";
import { api, errorText } from "../api";
import type { ConnectionConfig, Selection } from "../types";
import { ENV_LABEL } from "./ConnectionForm";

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
};

// 接続 ID と DB 名をつなぐキー。接続 ID は UUID なので "/" を含まない
const dbKey = (connId: string, db: string) => `${connId}/${db}`;
const connOf = (key: string) => key.split("/")[0];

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
}: Props) {
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [dbs, setDbs] = useState<Record<string, string[]>>({});
  const [dbOpen, setDbOpen] = useState<Record<string, boolean>>({});
  const [tables, setTables] = useState<Record<string, string[]>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);

  // 切断・保存（プールを閉じる）されたら、その接続の一覧キャッシュを捨てる
  useEffect(() => {
    const keep = (id: string) => connectedIds.has(id);
    setDbs((d) => Object.fromEntries(Object.entries(d).filter(([id]) => keep(id))));
    setDbOpen((d) => Object.fromEntries(Object.entries(d).filter(([k]) => keep(connOf(k)))));
    setTables((t) => Object.fromEntries(Object.entries(t).filter(([k]) => keep(connOf(k)))));
  }, [connectedIds]);

  const setError = (id: string, text: string) =>
    setErrors((e) => ({ ...e, [id]: text }));

  async function loadDatabases(c: ConnectionConfig) {
    setError(c.id, "");
    try {
      if (!connectedIds.has(c.id)) {
        await api.connect(c.id);
        onConnected(c.id);
      }
      const list = await api.listDatabases(c.id);
      setDbs((d) => ({ ...d, [c.id]: list }));
    } catch (e) {
      setError(c.id, errorText(e));
    }
  }

  async function toggleConnection(c: ConnectionConfig) {
    onSelect({ connectionId: c.id, database: null, table: null });
    if (expanded[c.id]) {
      setExpanded((x) => ({ ...x, [c.id]: false }));
      return;
    }
    setExpanded((x) => ({ ...x, [c.id]: true }));
    if (!dbs[c.id]) await loadDatabases(c);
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
    if (tables[key]) return;
    try {
      const list = await api.listTables(connId, db);
      setTables((t) => ({ ...t, [key]: list }));
    } catch (e) {
      setError(connId, errorText(e));
    }
  }

  function onRemoveClick(c: ConnectionConfig) {
    // 1 回目は確認状態にし、2 回目で実際に削除する
    if (confirmRemove !== c.id) return setConfirmRemove(c.id);
    setConfirmRemove(null);
    onRemove(c);
  }

  return (
    <div className="tree">
      <div className="tree-head">
        <span>接続</span>
        <button className="tree-btn" onClick={onAdd}>
          ＋ 追加
        </button>
      </div>

      {connections.length === 0 && (
        <div className="tree-empty">接続がありません。「＋ 追加」から登録してください。</div>
      )}

      {connections.map((c) => {
        const isOpen = !!expanded[c.id];
        const connected = connectedIds.has(c.id);
        const isSelected = selection?.connectionId === c.id && selection.database === null;
        return (
          <div key={c.id}>
            <div
              className={`tree-row${isSelected ? " selected" : ""}`}
              onClick={() => void toggleConnection(c)}
            >
              <span className="tree-arrow">{isOpen ? "▾" : "▸"}</span>
              <span className={`dot${connected ? " on" : ""}`} />
              <span className="tree-label">{c.name}</span>
              <span className={`env-badge ${c.environment}`}>{ENV_LABEL[c.environment]}</span>
              <span className="tree-actions" onClick={(e) => e.stopPropagation()}>
                {connected && (
                  <button className="tree-btn" onClick={() => void disconnect(c)}>
                    切断
                  </button>
                )}
                <button className="tree-btn" onClick={() => onEdit(c)}>
                  編集
                </button>
                <button
                  className={`tree-btn${confirmRemove === c.id ? " danger" : ""}`}
                  onClick={() => onRemoveClick(c)}
                >
                  {confirmRemove === c.id ? "本当に削除" : "削除"}
                </button>
              </span>
            </div>

            {errors[c.id] && <div className="tree-error">{errors[c.id]}</div>}

            {isOpen &&
              connected &&
              (dbs[c.id] ?? []).map((db) => {
                const key = dbKey(c.id, db);
                const dbSelected =
                  selection?.connectionId === c.id &&
                  selection.database === db &&
                  selection.table === null;
                return (
                  <div key={key}>
                    <div
                      className={`tree-row indent-1${dbSelected ? " selected" : ""}`}
                      onClick={() => void toggleDatabase(c.id, db)}
                    >
                      <span className="tree-arrow">{dbOpen[key] ? "▾" : "▸"}</span>
                      <span className="tree-label">{db}</span>
                    </div>
                    {dbOpen[key] &&
                      (tables[key] ?? []).map((t) => {
                        const tSelected =
                          selection?.connectionId === c.id &&
                          selection.database === db &&
                          selection.table === t;
                        return (
                          <div
                            key={t}
                            className={`tree-row indent-2${tSelected ? " selected" : ""}`}
                            onClick={() =>
                              onSelect({ connectionId: c.id, database: db, table: t })
                            }
                          >
                            <span className="tree-arrow" />
                            <span className="tree-label">{t}</span>
                          </div>
                        );
                      })}
                  </div>
                );
              })}
          </div>
        );
      })}
    </div>
  );
}
