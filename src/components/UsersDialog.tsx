import { useEffect, useState } from "react";
import { api, errorText } from "../api";
import { ENV_LABEL, policyLevel } from "../policy";
import type { ConnectionConfig, UserAccount } from "../types";
import ConfirmDialog from "./ConfirmDialog";

type Props = {
  /** 接続中のサーバーだけを選べる */
  connected: ConnectionConfig[];
  initialConnectionId: string | null;
  onClose: () => void;
};

// 付与・取り消しできる権限（バックエンドの一覧と同じ）
const PRIVILEGES = [
  "ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER",
  "INDEX", "EXECUTE", "CREATE VIEW", "SHOW VIEW", "TRIGGER", "EVENT", "REFERENCES",
];

type Panel =
  | { kind: "grants" }
  | { kind: "create" }
  | { kind: "grant" }
  | { kind: "revoke" };

// 一覧・権限の表示に、作成・削除・権限の付与と取り消しを加えた画面。
// 変更は「アカウントの変更」のポリシーで判定する（禁止は実行しない、警告は確認を出す）
export default function UsersDialog({ connected, initialConnectionId, onClose }: Props) {
  const [connId, setConnId] = useState<string>(
    initialConnectionId && connected.some((c) => c.id === initialConnectionId)
      ? initialConnectionId
      : connected[0]?.id ?? "",
  );
  const conn = connected.find((c) => c.id === connId);
  const [users, setUsers] = useState<UserAccount[]>([]);
  const [selected, setSelected] = useState<UserAccount | null>(null);
  const [grants, setGrants] = useState<string[]>([]);
  const [panel, setPanel] = useState<Panel>({ kind: "grants" });
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [pending, setPending] = useState<{ message: string; danger?: boolean; run: () => Promise<void> } | null>(null);

  // フォームの入力
  const [newUser, setNewUser] = useState("");
  const [newHost, setNewHost] = useState("%");
  const [newPassword, setNewPassword] = useState("");
  const [privs, setPrivs] = useState<string[]>(["SELECT"]);
  const [object, setObject] = useState("*.*");
  const [withGrant, setWithGrant] = useState(false);

  // 接続を変えたら、そのサーバーのユーザー一覧を読む
  useEffect(() => {
    if (!connId) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    setNotice(null);
    setSelected(null);
    setGrants([]);
    setPanel({ kind: "grants" });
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
    setPanel({ kind: "grants" });
    setError(null);
    setNotice(null);
    try {
      setGrants(await api.showGrants(connId, u.user, u.host));
    } catch (e) {
      setError(errorText(e));
    }
  }

  // 変更の前にポリシーを確かめる
  function guarded(message: string, run: () => Promise<void>, danger = false) {
    if (!conn) return;
    const level = policyLevel(conn.environment, "accountChange");
    if (level === "block") {
      setError(`${ENV_LABEL[conn.environment]}環境では「アカウントの変更」は禁止されています`);
      return;
    }
    if (level === "warn") {
      setPending({ message, danger, run });
      return;
    }
    void run();
  }

  // 変更を実行し、一覧を読み直す
  async function change(successText: string, fn: () => Promise<void>) {
    setError(null);
    setNotice(null);
    try {
      await fn();
      setNotice(successText);
      setPanel({ kind: "grants" });
      setReloadKey((k) => k + 1);
    } catch (e) {
      setError(errorText(e));
    }
  }

  function askCreate() {
    const user = newUser.trim();
    const host = newHost.trim() || "%";
    if (!user) {
      setError("ユーザー名を入力してください（匿名ユーザーは作れません）");
      return;
    }
    guarded(`ユーザー ${user}@${host} を作成します。`, () =>
      change(`${user}@${host} を作成しました`, async () => {
        await api.createUser(connId, user, host, newPassword || null);
        setNewPassword("");
      }),
    );
  }

  function askDrop() {
    if (!selected) return;
    const u = selected;
    const self = conn && u.user === conn.username;
    guarded(
      `${u.user}@${u.host} を削除します。${self ? "（接続に使っているユーザーです）" : ""}`,
      () => change(`${u.user}@${u.host} を削除しました`, () => api.dropUser(connId, u.user, u.host)),
      true,
    );
  }

  function askGrant(revoke: boolean) {
    if (!selected) return;
    const u = selected;
    const target = `${u.user}@${u.host}`;
    if (privs.length === 0) {
      setError("権限を 1 つ以上選んでください");
      return;
    }
    const text = `${target} に ${privs.join(", ")} を ${revoke ? "取り消し" : "付与"}します（対象：${object}）。`;
    guarded(
      text + (!revoke && withGrant ? " 他のユーザーへ権限を渡せる設定も付きます。" : ""),
      () =>
        change(`${target} の権限を${revoke ? "取り消し" : "付与"}しました`, () =>
          revoke
            ? api.revokePrivileges(connId, u.user, u.host, privs, object)
            : api.grantPrivileges(connId, u.user, u.host, privs, object, withGrant),
        ),
      revoke,
    );
  }

  const togglePriv = (p: string) =>
    setPrivs((cur) => (cur.includes(p) ? cur.filter((x) => x !== p) : [...cur, p]));

  const headerButtons = (
    <>
      <button onClick={() => setPanel({ kind: "create" })} disabled={!connId} className="primary">
        ＋ ユーザーを作成
      </button>
      <button onClick={() => setReloadKey((k) => k + 1)} disabled={loading || !connId}>
        再読込
      </button>
    </>
  );

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div className="modal wide" onClick={(e) => e.stopPropagation()} style={{ width: 800 }}>
        <div className="modal-head">
          <span className="modal-title">ユーザーと権限</span>
          {connected.length > 0 && (
            <select value={connId} onChange={(e) => setConnId(e.target.value)} style={{ marginRight: 8 }}>
              {connected.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}（{ENV_LABEL[c.environment]}）
                </option>
              ))}
            </select>
          )}
          {connected.length > 0 && headerButtons}
          <button onClick={onClose} style={{ fontSize: 12, padding: "4px 9px", marginLeft: 6 }}>
            ✕
          </button>
        </div>

        {connected.length === 0 ? (
          <div style={{ color: "var(--text-muted)", padding: 16 }}>
            接続中のサーバーがありません。先に接続してください。
          </div>
        ) : (
          <>
            {error && <div className="form-error">{error}</div>}
            {notice && <div className="form-ok">{notice}</div>}

            <div style={{ display: "flex", gap: 10, minHeight: 320, marginTop: 8 }}>
              {/* 左：ユーザー一覧 */}
              <div
                style={{
                  width: 240,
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

              {/* 右：権限・操作 */}
              <div style={{ flex: 1, minWidth: 0 }}>
                {panel.kind === "create" && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                    <div style={{ color: "var(--accent)", fontWeight: 600 }}>ユーザーを作成</div>
                    <label>
                      ユーザー名
                      <input value={newUser} onChange={(e) => setNewUser(e.target.value)} style={{ width: "100%" }} />
                    </label>
                    <label>
                      ホスト（% は任意の接続元）
                      <input value={newHost} onChange={(e) => setNewHost(e.target.value)} style={{ width: "100%" }} />
                    </label>
                    <label>
                      パスワード（空なら設定しない）
                      <input
                        type="password"
                        value={newPassword}
                        onChange={(e) => setNewPassword(e.target.value)}
                        style={{ width: "100%" }}
                      />
                    </label>
                    <div className="modal-actions">
                      <span className="spacer" />
                      <button onClick={() => setPanel({ kind: "grants" })}>戻る</button>
                      <button className="primary" onClick={askCreate}>
                        作成
                      </button>
                    </div>
                  </div>
                )}

                {(panel.kind === "grant" || panel.kind === "revoke") && selected && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                    <div style={{ color: "var(--accent)", fontWeight: 600 }}>
                      {panel.kind === "grant" ? "権限を付与" : "権限を取り消し"}：{selected.user}@{selected.host}
                    </div>
                    <div style={{ display: "flex", flexWrap: "wrap", gap: "4px 10px" }}>
                      {PRIVILEGES.map((p) => (
                        <label key={p} style={{ display: "flex", alignItems: "center", gap: 4 }}>
                          <input type="checkbox" checked={privs.includes(p)} onChange={() => togglePriv(p)} />
                          {p}
                        </label>
                      ))}
                    </div>
                    <label>
                      対象（*.* ／ データベース.* ／ データベース.テーブル）
                      <input value={object} onChange={(e) => setObject(e.target.value)} style={{ width: "100%" }} />
                    </label>
                    {panel.kind === "grant" && (
                      <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
                        <input type="checkbox" checked={withGrant} onChange={(e) => setWithGrant(e.target.checked)} />
                        他のユーザーへ権限を渡せる（WITH GRANT OPTION）
                      </label>
                    )}
                    <div className="modal-actions">
                      <span className="spacer" />
                      <button onClick={() => setPanel({ kind: "grants" })}>戻る</button>
                      <button
                        className={panel.kind === "grant" ? "primary" : "danger"}
                        onClick={() => askGrant(panel.kind === "revoke")}
                      >
                        {panel.kind === "grant" ? "付与" : "取り消し"}
                      </button>
                    </div>
                  </div>
                )}

                {panel.kind === "grants" && (
                  <>
                    {!selected && (
                      <div style={{ color: "var(--text-muted)", padding: 10 }}>
                        ユーザーを選ぶと、付与されている権限を表示します。
                      </div>
                    )}
                    {selected && (
                      <>
                        <div style={{ display: "flex", gap: 6, marginBottom: 6 }}>
                          <button onClick={() => setPanel({ kind: "grant" })}>権限を付与</button>
                          <button onClick={() => setPanel({ kind: "revoke" })}>権限を取り消し</button>
                          <span className="spacer" />
                          <button className="danger" onClick={askDrop}>
                            削除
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
                            maxHeight: "52vh",
                            overflow: "auto",
                            margin: 0,
                          }}
                        >
                          {grants.join("\n")}
                        </pre>
                      </>
                    )}
                  </>
                )}
              </div>
            </div>
          </>
        )}

        <div className="modal-actions">
          <span className="spacer" />
          <button className="primary" onClick={onClose}>
            閉じる
          </button>
        </div>

        {pending && (
          <ConfirmDialog
            title="アカウントの変更"
            message={pending.message}
            environment={conn?.environment ?? "development"}
            danger={pending.danger}
            onCancel={() => setPending(null)}
            onConfirm={() => {
              const r = pending.run;
              setPending(null);
              void r();
            }}
          />
        )}
      </div>
    </div>
  );
}
