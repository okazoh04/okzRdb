import { useEffect, useState } from "react";
import { api, errorText } from "../api";
import type { ConnectionConfig, UserAccount } from "../types";

type Props = {
  /** 接続中のサーバーだけを選べる */
  connected: ConnectionConfig[];
  initialConnectionId: string | null;
  onClose: () => void;
};

// ユーザーと権限の一覧（閲覧専用）。作成・削除・権限変更は、確認と権限の設計が済んでから入れる
export default function UsersDialog({ connected, initialConnectionId, onClose }: Props) {
  const [connId, setConnId] = useState<string>(
    initialConnectionId && connected.some((c) => c.id === initialConnectionId)
      ? initialConnectionId
      : connected[0]?.id ?? "",
  );
  const [users, setUsers] = useState<UserAccount[]>([]);
  const [selected, setSelected] = useState<UserAccount | null>(null);
  const [grants, setGrants] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  // 接続を変えたら、そのサーバーのユーザー一覧を読む
  useEffect(() => {
    if (!connId) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    setSelected(null);
    setGrants([]);
    api
      .listUsers(connId)
      .then((list) => {
        if (!cancelled) setUsers(list);
      })
      .catch((e) => {
        if (!cancelled) {
          setUsers([]);
          setError(errorText(e));
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [connId, reloadKey]);

  async function pick(u: UserAccount) {
    setSelected(u);
    setGrants([]);
    setError(null);
    try {
      setGrants(await api.showGrants(connId, u.user, u.host));
    } catch (e) {
      setError(errorText(e));
    }
  }

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div className="modal wide" onClick={(e) => e.stopPropagation()} style={{ width: 760 }}>
        <div className="modal-head">
          <span className="modal-title">ユーザーと権限</span>
          <select value={connId} onChange={(e) => setConnId(e.target.value)} style={{ marginRight: 8 }}>
            {connected.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
          <button onClick={() => setReloadKey((k) => k + 1)} disabled={loading || !connId}>
            再読込
          </button>
          <button onClick={onClose} style={{ fontSize: 12, padding: "4px 9px", marginLeft: 6 }}>
            ✕
          </button>
        </div>

        <div style={{ color: "var(--text-muted)", fontSize: 11, marginBottom: 10 }}>
          閲覧専用です。作成・削除・権限の変更はここでは行えません。
        </div>

        {connected.length === 0 && (
          <div style={{ color: "var(--text-muted)", padding: 16 }}>
            接続中のサーバーがありません。先に接続してください。
          </div>
        )}

        {error && <div className="form-error">{error}</div>}

        {connected.length > 0 && (
          <div style={{ display: "flex", gap: 10, minHeight: 300 }}>
            <div
              style={{
                width: 260,
                flexShrink: 0,
                border: "1px solid var(--border)",
                borderRadius: 4,
                overflow: "auto",
                maxHeight: "60vh",
              }}
            >
              {loading && <div style={{ padding: 10, color: "var(--text-muted)" }}>読み込み中…</div>}
              {!loading && users.length === 0 && !error && (
                <div style={{ padding: 10, color: "var(--text-muted)" }}>ユーザーがいません</div>
              )}
              {users.map((u) => {
                const isSel = selected?.user === u.user && selected?.host === u.host;
                return (
                  <div
                    key={`${u.user}@${u.host}`}
                    onClick={() => void pick(u)}
                    style={{
                      padding: "5px 10px",
                      cursor: "pointer",
                      fontSize: 12,
                      background: isSel ? "var(--surface2)" : "transparent",
                      borderBottom: "1px solid var(--surface)",
                    }}
                  >
                    <span style={{ color: "var(--text)" }}>{u.user || "（匿名）"}</span>
                    <span style={{ color: "var(--text-muted)" }}>@{u.host}</span>
                  </div>
                );
              })}
            </div>

            <div style={{ flex: 1, minWidth: 0 }}>
              {!selected && (
                <div style={{ color: "var(--text-muted)", padding: 10 }}>
                  ユーザーを選ぶと、付与されている権限を表示します。
                </div>
              )}
              {selected && (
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
                    margin: 0,
                  }}
                >
                  {grants.join("\n")}
                </pre>
              )}
            </div>
          </div>
        )}

        <div className="modal-actions">
          <span className="spacer" />
          <button className="primary" onClick={onClose}>
            閉じる
          </button>
        </div>
      </div>
    </div>
  );
}
