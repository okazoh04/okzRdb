import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { homeDir, join } from "@tauri-apps/api/path";
import { api, errorText } from "../api";
import { ENVIRONMENT_TIERS, envLabel } from "../policy";
import { useI18n } from "../i18n";
import { DEFAULT_PORT } from "../types";
import type { ConnectionConfig, ConnectProgress, DbKind, EnvironmentTier, SshConfig } from "../types";
import { overlayClose } from "../lib/overlayClose";
import { withConnectProgress } from "../lib/connectProgress";
import ConnectSteps from "./ConnectSteps";

const EMPTY: ConnectionConfig = {
  id: "",
  name: "",
  kind: "mariadb",
  environment: "development",
  host: "127.0.0.1",
  port: DEFAULT_PORT.mariadb,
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
  const { t, tpl } = useI18n();
  const [form, setForm] = useState<ConnectionConfig>(initial ?? EMPTY);
  const [sshOn, setSshOn] = useState(!!initial?.ssh);
  const [ssh, setSsh] = useState<SshConfig>(initial?.ssh ?? EMPTY_SSH);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  // テスト接続の段階（テスト中と失敗したときに出す。成功したら消す）
  const [progress, setProgress] = useState<ConnectProgress | null>(null);

  const set = <K extends keyof ConnectionConfig>(key: K, value: ConnectionConfig[K]) =>
    setForm((f) => ({ ...f, [key]: value }));
  // 種類を変えたとき、ポートが前の種類の既定値のままなら、新しい種類の既定値にする
  const setKind = (kind: DbKind) =>
    setForm((f) => ({ ...f, kind, port: f.port === DEFAULT_PORT[f.kind] ? DEFAULT_PORT[kind] : f.port }));
  const setSshField = <K extends keyof SshConfig>(key: K, value: SshConfig[K]) =>
    setSsh((s) => ({ ...s, [key]: value }));
  // 鍵ファイルを選ぶ。~/.ssh は隠しフォルダでたどりにくいので、入力済みのパスか ~/.ssh から開く
  const browseKeyFile = async () => {
    const home = await homeDir();
    const current = ssh.keyFile.trim();
    const defaultPath = current
      ? current.startsWith("~/") ? await join(home, current.slice(2)) : current
      : await join(home, ".ssh");
    const path = await open({ multiple: false, directory: false, defaultPath });
    if (typeof path === "string") setSshField("keyFile", path);
  };

  function validate(): string | null {
    if (!form.name.trim()) return t.conn.valName;
    if (!form.host.trim()) return t.conn.valHost;
    if (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535) return t.conn.valPort;
    if (!form.username.trim()) return t.conn.valUser;
    if (sshOn) {
      if (!ssh.host.trim()) return t.conn.valSshHost;
      if (!Number.isInteger(ssh.port) || ssh.port < 1 || ssh.port > 65535) return t.conn.valSshPort;
      if (!ssh.username.trim()) return t.conn.valSshUser;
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
    setMessage(null);
    const token = crypto.randomUUID();
    try {
      const version = await withConnectProgress(
        token,
        (update) => setProgress((p) => update(p ?? {})),
        () => api.testConnection(payload(), token),
      );
      setProgress(null);
      setMessage({ ok: true, text: tpl(t.conn.testOk, { version }) });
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
    <div className="modal-overlay" {...overlayClose(onClose)}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <span className="modal-title">{initial ? t.conn.titleEdit : t.conn.titleNew}</span>
          <button onClick={onClose} style={{ fontSize: 14, padding: "4px 10px" }}>
            ✕
          </button>
        </div>

        <Section title={t.conn.secBasic}>
          <Field label={t.conn.name}>
            <input value={form.name} onChange={(e) => set("name", e.target.value)} style={{ width: "100%" }} />
          </Field>
          <Field label={t.conn.kind}>
            <select value={form.kind} onChange={(e) => setKind(e.target.value as DbKind)} style={{ width: "100%" }}>
              <option value="mariadb">MariaDB</option>
              <option value="postgres">PostgreSQL</option>
            </select>
          </Field>
          <Field label={t.conn.environment}>
            <select
              value={form.environment}
              onChange={(e) => set("environment", e.target.value as EnvironmentTier)}
              style={{ width: "100%" }}
            >
              {ENVIRONMENT_TIERS.map((env: EnvironmentTier) => (
                <option key={env} value={env}>
                  {envLabel(env)}
                </option>
              ))}
            </select>
          </Field>
          <Field label={sshOn ? t.conn.dbHostPort : t.conn.hostPort}>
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
          <Field label={form.kind === "postgres" ? t.conn.pgDatabase : t.conn.defaultDb}>
            <input
              value={form.database ?? ""}
              onChange={(e) => set("database", e.target.value)}
              placeholder={form.kind === "postgres" ? "postgres" : undefined}
              style={{ width: "100%" }}
            />
          </Field>
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "var(--text-sub)" }}>
            <input type="checkbox" checked={form.tls} onChange={(e) => set("tls", e.target.checked)} />
            {t.conn.tls}
          </label>
        </Section>

        <Section title={t.conn.secAuth}>
          <Field label={t.conn.username}>
            <input value={form.username} onChange={(e) => set("username", e.target.value)} style={{ width: "100%" }} />
          </Field>
          <Field label={t.conn.password}>
            <input
              type="password"
              value={form.password}
              onChange={(e) => set("password", e.target.value)}
              style={{ width: "100%" }}
            />
          </Field>
        </Section>

        <Section title={t.conn.secSsh}>
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "var(--text-sub)", marginBottom: 8 }}>
            <input type="checkbox" checked={sshOn} onChange={(e) => setSshOn(e.target.checked)} />
            {t.conn.sshUse}
          </label>

          {sshOn && (
            <>
              <Field label={t.conn.sshHostPort}>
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
              <Field label={t.conn.sshUser}>
                <input
                  value={ssh.username}
                  onChange={(e) => setSshField("username", e.target.value)}
                  style={{ width: "100%" }}
                />
              </Field>
              <Field label={t.conn.sshPassword}>
                <input
                  type="password"
                  value={ssh.password}
                  onChange={(e) => setSshField("password", e.target.value)}
                  style={{ width: "100%" }}
                />
              </Field>
              <Field label={t.conn.keyFile}>
                <div className="field-inline">
                  <input
                    placeholder="~/.ssh/id_ed25519"
                    value={ssh.keyFile}
                    onChange={(e) => setSshField("keyFile", e.target.value)}
                    style={{ flex: 1 }}
                  />
                  <button type="button" onClick={browseKeyFile} style={{ flexShrink: 0 }}>
                    {t.conn.browseFile}
                  </button>
                </div>
              </Field>
              <div className="field-hint">{t.conn.sshAuthHint}</div>
              <Field label={t.conn.hostKey}>
                <div className="field-inline">
                  <span className="fingerprint">
                    {ssh.hostKeyFingerprint ?? t.conn.hostKeyUnrecorded}
                  </span>
                  {ssh.hostKeyFingerprint && (
                    <button onClick={() => setSshField("hostKeyFingerprint", null)}>{t.conn.resetHostKey}</button>
                  )}
                </div>
              </Field>
            </>
          )}
        </Section>

        {progress && (
          <div style={{ marginBottom: 6 }}>
            <ConnectSteps sshEnabled={sshOn} kind={form.kind} progress={progress} />
          </div>
        )}
        {message && <div className={message.ok ? "form-ok" : "form-error"}>{message.text}</div>}

        <div className="modal-actions">
          <button onClick={onTest} disabled={busy}>
            {t.conn.testConnection}
          </button>
          <span className="spacer" />
          <button onClick={onClose} disabled={busy}>
            {t.common.cancel}
          </button>
          <button className="primary" onClick={onSave} disabled={busy}>
            {t.common.save}
          </button>
        </div>
      </div>
    </div>
  );
}
