import { useState } from "react";
import {
  ENVIRONMENT_TIERS,
  ENV_COLOR,
  OPERATION_KEYS,
  PERMISSION_LEVELS,
  currentPolicy,
  envLabel,
  opLabel,
  permLabel,
  savePolicy,
} from "../policy";
import { useI18n } from "../i18n";
import { loadImportCommitRows, parseCommitRows, saveImportCommitRows } from "../lib/settings";
import type { OperationKey, PermissionLevel, PolicyMatrix } from "../policy";
import type { EnvironmentTier } from "../types";
import { overlayClose } from "../lib/overlayClose";

const LEVEL_COLOR: Record<PermissionLevel, string> = {
  allow: "var(--green)",
  warn: "var(--yellow)",
  block: "var(--red)",
};

// 設定画面。環境 × 操作の権限（okzMongo のポリシー設定と同じ作り）と、インポートの設定を変える
export default function PolicySettings({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<PolicyMatrix>(() => currentPolicy());
  const [commitRows, setCommitRows] = useState(() => String(loadImportCommitRows()));
  const [error, setError] = useState<string | null>(null);
  const commitRowsValue = parseCommitRows(commitRows);

  const setCell = (env: EnvironmentTier, op: OperationKey, level: PermissionLevel) =>
    setDraft((prev) => ({ ...prev, [env]: { ...prev[env], [op]: level } }));

  // 保存はバックエンドへ。以後の判定（禁止）はそちらで行う
  const handleSave = async () => {
    if (commitRowsValue === null) return;
    try {
      await savePolicy(draft);
      saveImportCommitRows(commitRowsValue);
      onClose();
    } catch (e) {
      setError(typeof e === "string" ? e : String(e));
    }
  };

  const cell: React.CSSProperties = { padding: "6px 8px", textAlign: "center" };

  return (
    <div className="modal-overlay" {...overlayClose(onClose)}>
      <div className="modal wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <span className="modal-title">{t.settings.title}</span>
          <button onClick={onClose} style={{ fontSize: 12, padding: "4px 9px" }}>
            ✕
          </button>
        </div>
        <div className="form-section-title">{t.policy.title}</div>
        <div style={{ color: "var(--text-muted)", fontSize: 11, marginBottom: 12 }}>
          {t.policy.hint}
        </div>

        <table className="policy-table">
          <thead>
            <tr>
              <th style={{ ...cell, textAlign: "left", color: "var(--text-muted)" }} />
              {ENVIRONMENT_TIERS.map((env) => (
                <th key={env} style={{ ...cell, color: ENV_COLOR[env], fontWeight: 700 }}>
                  {envLabel(env)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {OPERATION_KEYS.map((op) => (
              <tr key={op}>
                <td style={{ ...cell, textAlign: "left", color: "var(--text)" }}>{opLabel(op)}</td>
                {ENVIRONMENT_TIERS.map((env) => (
                  <td key={env} style={cell}>
                    <select
                      value={draft[env][op]}
                      onChange={(e) => setCell(env, op, e.target.value as PermissionLevel)}
                      style={{ fontSize: 11, padding: "3px 22px 3px 8px", color: LEVEL_COLOR[draft[env][op]], fontWeight: 600 }}
                    >
                      {PERMISSION_LEVELS.map((level) => (
                        <option key={level} value={level}>
                          {permLabel(level)}
                        </option>
                      ))}
                    </select>
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>

        <div className="form-section-title" style={{ marginTop: 16 }}>
          {t.settings.importSection}
        </div>
        <div className="field">
          <span className="field-label">{t.settings.commitRows}</span>
          <input
            value={commitRows}
            inputMode="numeric"
            onChange={(e) => setCommitRows(e.target.value)}
            style={{ width: 120 }}
          />
        </div>
        <div className="field-hint">{t.settings.commitRowsHint}</div>
        {commitRowsValue === null && <div className="form-error">{t.settings.commitRowsInvalid}</div>}

        {error && <div className="form-error">{error}</div>}
        <div className="modal-actions">
          <span className="spacer" />
          <button onClick={onClose}>{t.common.cancel}</button>
          <button className="primary" onClick={handleSave} disabled={commitRowsValue === null}>
            {t.common.save}
          </button>
        </div>
      </div>
    </div>
  );
}
