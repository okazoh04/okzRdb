import { useState } from "react";
import { api, errorText } from "../api";
import type { ConnectionConfig, EnvironmentTier, SshConfig } from "../types";

export const ENV_LABEL: Record<EnvironmentTier, string> = {
  production: "本番",
  staging: "検証",
  development: "開発",
};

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

type Props = {
  /** null なら新規追加 */
  initial: ConnectionConfig | null;
  onSaved: (saved: ConnectionConfig) => void;
  onClose: () => void;
};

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
        ? {
            ...ssh,
            host: ssh.host.trim(),
            username: ssh.username.trim(),
            keyFile: ssh.keyFile.trim(),
          }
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
      const saved = await api.saveConnection(payload());
      onSaved(saved);
    } catch (e) {
      setMessage({ ok: false, text: errorText(e) });
      setBusy(false);
    }
  }

  return (
    <div className="modal-overlay" onMouseDown={onClose}>
      <div className="modal" onMouseDown={(e) => e.stopPropagation()}>
        <div className="modal-title">{initial ? "接続を編集" : "接続を追加"}</div>

        <label className="form-row">
          <span>名前</span>
          <input value={form.name} onChange={(e) => set("name", e.target.value)} />
        </label>
        <label className="form-row">
          <span>環境</span>
          <select
            value={form.environment}
            onChange={(e) => set("environment", e.target.value as EnvironmentTier)}
          >
            {(Object.keys(ENV_LABEL) as EnvironmentTier[]).map((env) => (
              <option key={env} value={env}>
                {ENV_LABEL[env]}
              </option>
            ))}
          </select>
        </label>
        <div className="form-row">
          <span>{sshOn ? "DB ホスト / ポート" : "ホスト / ポート"}</span>
          <div className="form-inline">
            <input value={form.host} onChange={(e) => set("host", e.target.value)} />
            <input
              className="port"
              type="number"
              value={form.port}
              onChange={(e) => set("port", Number(e.target.value))}
            />
          </div>
        </div>
        {sshOn && (
          <div className="form-hint">
            SSH 経由のときは、SSH サーバーから見た DB の位置を入力します（例: 127.0.0.1）。
          </div>
        )}
        <label className="form-row">
          <span>ユーザー名</span>
          <input value={form.username} onChange={(e) => set("username", e.target.value)} />
        </label>
        <label className="form-row">
          <span>パスワード</span>
          <input
            type="password"
            value={form.password}
            onChange={(e) => set("password", e.target.value)}
          />
        </label>
        <label className="form-row">
          <span>既定のDB（任意）</span>
          <input value={form.database ?? ""} onChange={(e) => set("database", e.target.value)} />
        </label>
        <label className="form-row check">
          <span>TLS</span>
          <input type="checkbox" checked={form.tls} onChange={(e) => set("tls", e.target.checked)} />
        </label>

        <div className="form-section">
          <label className="form-row check">
            <span>SSH トンネル</span>
            <input type="checkbox" checked={sshOn} onChange={(e) => setSshOn(e.target.checked)} />
          </label>

          {sshOn && (
            <>
              <div className="form-row">
                <span>SSH ホスト / ポート</span>
                <div className="form-inline">
                  <input value={ssh.host} onChange={(e) => setSshField("host", e.target.value)} />
                  <input
                    className="port"
                    type="number"
                    value={ssh.port}
                    onChange={(e) => setSshField("port", Number(e.target.value))}
                  />
                </div>
              </div>
              <label className="form-row">
                <span>SSH ユーザー</span>
                <input
                  value={ssh.username}
                  onChange={(e) => setSshField("username", e.target.value)}
                />
              </label>
              <label className="form-row">
                <span>SSH パスワード</span>
                <input
                  type="password"
                  value={ssh.password}
                  onChange={(e) => setSshField("password", e.target.value)}
                />
              </label>
              <label className="form-row">
                <span>鍵ファイル（任意）</span>
                <input
                  placeholder="~/.ssh/id_ed25519"
                  value={ssh.keyFile}
                  onChange={(e) => setSshField("keyFile", e.target.value)}
                />
              </label>
              <div className="form-row">
                <span>ホストキー</span>
                <div className="form-inline">
                  <span className="fingerprint">
                    {ssh.hostKeyFingerprint ?? "未記録（初回接続時に記録されます）"}
                  </span>
                  {ssh.hostKeyFingerprint && (
                    <button onClick={() => setSshField("hostKeyFingerprint", null)}>
                      リセット
                    </button>
                  )}
                </div>
              </div>
            </>
          )}
        </div>

        {message && <div className={message.ok ? "form-ok" : "form-error"}>{message.text}</div>}

        <div className="modal-actions">
          <button onClick={onTest} disabled={busy}>
            テスト接続
          </button>
          <span className="spacer" />
          <button className="ghost" onClick={onClose} disabled={busy}>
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
