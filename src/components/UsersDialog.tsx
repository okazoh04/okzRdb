import { useEffect, useState } from "react";
import { api, errorText } from "../api";
import { envLabel } from "../policy";
import { useI18n } from "../i18n";
import { useGuard } from "../PolicyGuard";
import type { ConnectionConfig, DbKind, UserAccount } from "../types";
import { overlayClose } from "../lib/overlayClose";

type Props = {
  /** 接続中のサーバーだけを選べる */
  connected: ConnectionConfig[];
  initialConnectionId: string | null;
  onClose: () => void;
};

// 付与・取り消しできる権限（バックエンドの一覧と同じ）
const PRIVILEGES: Record<DbKind, string[]> = {
  mariadb: [
    "ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER",
    "INDEX", "EXECUTE", "CREATE VIEW", "SHOW VIEW", "TRIGGER", "EVENT", "REFERENCES",
  ],
  // USAGE・CREATE はスキーマ（対象が「スキーマ」）に、それ以外はテーブルに付ける
  postgres: [
    "ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER",
    "USAGE", "CREATE",
  ],
};

// 権限の対象の初期値
const DEFAULT_OBJECT: Record<DbKind, string> = { mariadb: "*.*", postgres: "public.*" };

type Panel =
  | { kind: "grants" }
  | { kind: "create" }
  | { kind: "grant" }
  | { kind: "revoke" };

// 一覧・権限の表示に、作成・削除・権限の付与と取り消しを加えた画面。
// 変更は「アカウントの変更」のポリシーで判定する（禁止は実行しない、警告は確認を出す）
export default function UsersDialog({ connected, initialConnectionId, onClose }: Props) {
  const { t, tpl } = useI18n();
  const [connId, setConnId] = useState<string>(
    initialConnectionId && connected.some((c) => c.id === initialConnectionId)
      ? initialConnectionId
      : connected[0]?.id ?? "",
  );
  const conn = connected.find((c) => c.id === connId);
  const kind: DbKind = conn?.kind ?? "mariadb";
  // PostgreSQL のロールにはホストが無い
  const hasHost = kind === "mariadb";
  const account = (u: UserAccount) => (hasHost ? `${u.user}@${u.host}` : u.user);
  const [users, setUsers] = useState<UserAccount[]>([]);
  const [selected, setSelected] = useState<UserAccount | null>(null);
  const [grants, setGrants] = useState<string[]>([]);
  const [panel, setPanel] = useState<Panel>({ kind: "grants" });
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const guard = useGuard();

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
    setObject(DEFAULT_OBJECT[kind]);
    setPrivs((cur) => cur.filter((p) => PRIVILEGES[kind].includes(p)));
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
  }, [connId, kind, reloadKey]);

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

  // 変更の前にポリシーを確かめる（警告なら確認、禁止なら知らせる）
  async function guarded(detail: string, run: () => Promise<void>) {
    if (!conn) return;
    if (await guard({ env: conn.environment, op: "accountChange", detail })) await run();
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
    const host = hasHost ? newHost.trim() || "%" : "";
    if (!user) {
      setError(t.errors.userNameRequired);
      return;
    }
    const target = account({ user, host });
    void guarded(tpl(t.users.createConfirm, { account: target }), () =>
      change(tpl(t.users.createDone, { account: target }), async () => {
        await api.createUser(connId, user, host, newPassword || null);
        setNewPassword("");
      }),
    );
  }

  function askDrop() {
    if (!selected) return;
    const u = selected;
    const self = conn && u.user === conn.username;
    void guarded(
      tpl(t.users.dropConfirm, { account: account(u), self: self ? t.users.dropSelfNote : "" }),
      () => change(tpl(t.users.dropDone, { account: account(u) }), () => api.dropUser(connId, u.user, u.host)),
    );
  }

  function askGrant(revoke: boolean) {
    if (!selected) return;
    const u = selected;
    const target = account(u);
    if (privs.length === 0) {
      setError(t.errors.privRequired);
      return;
    }
    const text = tpl(t.users.grantConfirm, { account: target, privs: privs.join(", "), action: revoke ? t.common.revoke : t.common.grant, object });
    void guarded(
      text + (!revoke && withGrant ? t.users.grantConfirmNote : ""),
      () =>
        change(revoke ? tpl(t.users.revokeDone, { account: target }) : tpl(t.users.grantDone, { account: target }), () =>
          revoke
            ? api.revokePrivileges(connId, u.user, u.host, privs, object)
            : api.grantPrivileges(connId, u.user, u.host, privs, object, withGrant),
        ),
    );
  }

  const togglePriv = (p: string) =>
    setPrivs((cur) => (cur.includes(p) ? cur.filter((x) => x !== p) : [...cur, p]));

  const headerButtons = (
    <>
      <button onClick={() => setPanel({ kind: "create" })} disabled={!connId} className="primary">
        {t.users.newUser}
      </button>
      <button onClick={() => setReloadKey((k) => k + 1)} disabled={loading || !connId}>
        {t.common.reload}
      </button>
    </>
  );

  return (
    <div className="modal-overlay" {...overlayClose(onClose)}>
      <div className="modal wide" onClick={(e) => e.stopPropagation()} style={{ width: 800 }}>
        <div className="modal-head">
          <span className="modal-title">{t.users.title}</span>
          {connected.length > 0 && (
            <select value={connId} onChange={(e) => setConnId(e.target.value)} style={{ marginRight: 8 }}>
              {connected.map((c) => (
                <option key={c.id} value={c.id}>
                  {tpl(t.users.connectedOption, { name: c.name, env: envLabel(c.environment) })}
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
            {t.users.noConnections}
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
                {loading && <div style={{ padding: 10, color: "var(--text-muted)" }}>{t.common.loading}</div>}
                {!loading && users.length === 0 && !error && (
                  <div style={{ padding: 10, color: "var(--text-muted)" }}>{t.users.noUsers}</div>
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
                      <span style={{ color: "var(--text)" }}>{u.user || t.users.anonymous}</span>
                      {hasHost && <span style={{ color: "var(--text-muted)" }}>@{u.host}</span>}
                    </div>
                  );
                })}
              </div>

              {/* 右：権限・操作 */}
              <div style={{ flex: 1, minWidth: 0 }}>
                {panel.kind === "create" && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                    <div style={{ color: "var(--accent)", fontWeight: 600 }}>{t.users.createTitle}</div>
                    <label>
                      {t.users.userName}
                      <input value={newUser} onChange={(e) => setNewUser(e.target.value)} style={{ width: "100%" }} />
                    </label>
                    {hasHost && (
                      <label>
                        {t.users.hostLabel}
                        <input value={newHost} onChange={(e) => setNewHost(e.target.value)} style={{ width: "100%" }} />
                      </label>
                    )}
                    <label>
                      {t.users.passwordOptional}
                      <input
                        type="password"
                        value={newPassword}
                        onChange={(e) => setNewPassword(e.target.value)}
                        style={{ width: "100%" }}
                      />
                    </label>
                    <div className="modal-actions">
                      <span className="spacer" />
                      <button onClick={() => setPanel({ kind: "grants" })}>{t.common.back}</button>
                      <button className="primary" onClick={askCreate}>
                        {t.common.create}
                      </button>
                    </div>
                  </div>
                )}

                {(panel.kind === "grant" || panel.kind === "revoke") && selected && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 8, fontSize: 12 }}>
                    <div style={{ color: "var(--accent)", fontWeight: 600 }}>
                      {panel.kind === "grant" ? t.users.grantPrivs : t.users.revokePrivs}：{account(selected)}
                    </div>
                    <div style={{ display: "flex", flexWrap: "wrap", gap: "4px 10px" }}>
                      {PRIVILEGES[kind].map((p) => (
                        <label key={p} style={{ display: "flex", alignItems: "center", gap: 4 }}>
                          <input type="checkbox" checked={privs.includes(p)} onChange={() => togglePriv(p)} />
                          {p}
                        </label>
                      ))}
                    </div>
                    <label>
                      {kind === "postgres" ? t.users.pgTargetLabel : t.users.targetLabel}
                      <input value={object} onChange={(e) => setObject(e.target.value)} style={{ width: "100%" }} />
                    </label>
                    {panel.kind === "grant" && (
                      <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
                        <input type="checkbox" checked={withGrant} onChange={(e) => setWithGrant(e.target.checked)} />
                        {t.users.withGrantOption}
                      </label>
                    )}
                    <div className="modal-actions">
                      <span className="spacer" />
                      <button onClick={() => setPanel({ kind: "grants" })}>{t.common.back}</button>
                      <button
                        className={panel.kind === "grant" ? "primary" : "danger"}
                        onClick={() => askGrant(panel.kind === "revoke")}
                      >
                        {panel.kind === "grant" ? t.users.grantButton : t.users.revokeButton}
                      </button>
                    </div>
                  </div>
                )}

                {panel.kind === "grants" && (
                  <>
                    {!selected && (
                      <div style={{ color: "var(--text-muted)", padding: 10 }}>
                        {t.users.selectHint}
                      </div>
                    )}
                    {selected && (
                      <>
                        <div style={{ display: "flex", gap: 6, marginBottom: 6 }}>
                          <button onClick={() => setPanel({ kind: "grant" })}>{t.users.grantPrivs}</button>
                          <button onClick={() => setPanel({ kind: "revoke" })}>{t.users.revokePrivs}</button>
                          <span className="spacer" />
                          <button className="danger" onClick={askDrop}>
                            {t.users.deleteButton}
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
            {t.common.close}
          </button>
        </div>

      </div>
    </div>
  );
}
