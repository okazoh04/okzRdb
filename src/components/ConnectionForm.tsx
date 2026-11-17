import { useState } from "react";
import { api, errorText } from "../api";
import { ENV_LABEL } from "../policy";
import type { ConnectionConfig, EnvironmentTier, SshConfig } from "../types";

const EMPTY: ConnectionConfig = {
  id: "",
  name: "",
  environment: "development",
  host: "127.0.0.1",
  port: 3306,
  username: "",
  password: "",
  database: null,
  tls: false,
  ssh: null,
};

const EMPTY_SSH: SshConfig = {
  host: "",
  port: 22,
  username: "",
  password: "",
  keyFile: "",
  hostKeyFingerprint: null,
};

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      {children}
    </div>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div style={{ marginBottom: 12 }}>
      <div className="form-section-title">{title}</div>
      {children}
    </div>
  );
}

type Props = {
  /** null なら新規追加 */
  initial: ConnectionConfig | null;
  onSaved: (saved: ConnectionConfig) => void;
  onClose: () => void;
};

// 接続の追加・編集（okzMongo の接続フォームと同じ区切り：基本・認証・SSH）
export default function ConnectionForm({ initial, onSaved, onClose }: Props) {
  const [form, setForm] = useState<ConnectionConfig>(initial ?? EMPTY);
  const [sshOn, setSshOn] = useState(!!initial?.ssh);
  const [ssh, setSsh] = useState<SshConfig>(initial?.ssh ?? EMPTY_SSH);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const set = <K extends keyof ConnectionConfig>(key: K, value: ConnectionConfig[K]) =>
    setForm((f) => ({ ...f, [key]: value }));
  const setSshField = <K extends keyof SshConfig>(key: K, value: SshConfig[K]) =>
    setSsh((s) => ({ ...s, [key]: value }));

  function validate(): string | null {
    if (!form.name.trim()) return "名前を入力してください";
    if (!form.host.trim()) return "ホストを入力してください";
    if (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535)
      return "ポートは 1〜65535 の数字で入力してください";
    if (!form.username.trim()) return "ユーザー名を入力してください";
    if (sshOn) {
      if (!ssh.host.trim()) return "SSH のホストを入力してください";
      if (!Number.isInteger(ssh.port) || ssh.port < 1 || ssh.port > 65535)
        return "SSH のポートは 1〜65535 の数字で入力してください";
      if (!ssh.username.trim()) return "SSH のユーザー名を入力してください";
      if (!ssh.password && !ssh.keyFile.trim())
        return "SSH のパスワードか鍵ファイルのどちらかを入力してください";
    }
    return null;
  }

  function payload(): ConnectionConfig {
    return {
      ...form,
      name: form.name.trim(),
      host: form.host.trim(),
      username: form.username.trim(),
      database: form.database?.trim() ? form.database.trim() : null,
      ssh: sshOn
        ? { ...ssh, host: ssh.host.trim(), username: ssh.username.trim(), keyFile: ssh.keyFile.trim() }
        : null,
    };
  }

  async function onTest() {
    const err = validate();
    if (err) return setMessage({ ok: false, text: err });
    setBusy(true);
    try {
      const version = await api.testConnection(payload());
      setMessage({ ok: true, text: `接続できました（${version}）` });
    } catch (e) {
      setMessage({ ok: false, text: errorText(e) });
    } finally {
      setBusy(false);
    }
  }

  async function onSave() {
    const err = validate();
    if (err) return setMessage({ ok: false, text: err });
    setBusy(true);
    try {
      onSaved(await api.saveConnection(payload()));
    } catch (e) {
      setMessage({ ok: false, text: errorText(e) });
      setBusy(false);
    }
  }

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <span className="modal-title">{initial ? "接続を編集" : "接続を追加"}</span>
          <button onClick={onClose} style={{ fontSize: 14, padding: "4px 10px" }}>
            ✕
          </button>
        </div>

        <Section title="基本">
          <Field label="名前">
            <input value={form.name} onChange={(e) => set("name", e.target.value)} style={{ width: "100%" }} />
          </Field>
          <Field label="環境">
            <select
              value={form.environment}
              onChange={(e) => set("environment", e.target.value as EnvironmentTier)}
              style={{ width: "100%" }}
            >
              {(Object.keys(ENV_LABEL) as EnvironmentTier[]).map((env) => (
                <option key={env} value={env}>
                  {ENV_LABEL[env]}
                </option>
              ))}
            </select>
          </Field>
          <Field label={sshOn ? "DB ホスト / ポート（SSH サーバーから見た位置）" : "ホスト / ポート"}>
            <div className="field-inline">
              <input value={form.host} onChange={(e) => set("host", e.target.value)} style={{ flex: 1 }} />
              <input
                className="port"
                type="number"
                value={form.port}
                onChange={(e) => set("port", Number(e.target.value))}
              />
            </div>
          </Field>
          <Field label="既定のデータベース（任意）">
            <input
              value={form.database ?? ""}
              onChange={(e) => set("database", e.target.value)}
              style={{ width: "100%" }}
            />
          </Field>
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "var(--text-sub)" }}>
            <input type="checkbox" checked={form.tls} onChange={(e) => set("tls", e.target.checked)} />
            TLS を使う
          </label>
        </Section>

        <Section title="認証">
          <Field label="ユーザー名">
            <input value={form.username} onChange={(e) => set("username", e.target.value)} style={{ width: "100%" }} />
          </Field>
          <Field label="パスワード">
            <input
              type="password"
              value={form.password}
              onChange={(e) => set("password", e.target.value)}
              style={{ width: "100%" }}
            />
          </Field>
        </Section>

        <Section title="SSH トンネル">
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "var(--text-sub)", marginBottom: 8 }}>
            <input type="checkbox" checked={sshOn} onChange={(e) => setSshOn(e.target.checked)} />
            SSH トンネル経由で接続する
          </label>

          {sshOn && (
            <>
              <Field label="SSH ホスト / ポート">
                <div className="field-inline">
                  <input value={ssh.host} onChange={(e) => setSshField("host", e.target.value)} style={{ flex: 1 }} />
                  <input
                    className="port"
                    type="number"
                    value={ssh.port}
                    onChange={(e) => setSshField("port", Number(e.target.value))}
                  />
                </div>
              </Field>
              <Field label="SSH ユーザー">
                <input
                  value={ssh.username}
                  onChange={(e) => setSshField("username", e.target.value)}
                  style={{ width: "100%" }}
                />
              </Field>
              <Field label="SSH パスワード">
                <input
                  type="password"
                  value={ssh.password}
                  onChange={(e) => setSshField("password", e.target.value)}
                  style={{ width: "100%" }}
                />
              </Field>
              <Field label="鍵ファイル（任意）">
                <input
                  placeholder="~/.ssh/id_ed25519"
                  value={ssh.keyFile}
                  onChange={(e) => setSshField("keyFile", e.target.value)}
                  style={{ width: "100%" }}
                />
              </Field>
              <Field label="ホストキー">
                <div className="field-inline">
                  <span className="fingerprint">
                    {ssh.hostKeyFingerprint ?? "未記録（初回接続時に記録されます）"}
                  </span>
                  {ssh.hostKeyFingerprint && (
                    <button onClick={() => setSshField("hostKeyFingerprint", null)}>リセット</button>
                  )}
                </div>
              </Field>
            </>
          )}
        </Section>

        {message && <div className={message.ok ? "form-ok" : "form-error"}>{message.text}</div>}

        <div className="modal-actions">
          <button onClick={onTest} disabled={busy}>
            テスト接続
          </button>
          <span className="spacer" />
          <button onClick={onClose} disabled={busy}>
            キャンセル
          </button>
          <button className="primary" onClick={onSave} disabled={busy}>
            保存
          </button>
        </div>
      </div>
    </div>
  );
}
