import type { ReactNode } from "react";
import type { EnvironmentTier } from "../types";
import { ENV_COLOR, envLabel } from "../policy";
import { useI18n } from "../i18n";
import { overlayClose } from "../lib/overlayClose";

type Props = {
  title: string;
  message: string;
  environment: EnvironmentTier;
  danger?: boolean;
  /** 確認文の下に置く入力欄など */
  children?: ReactNode;
  /** false なら実行ボタンを押せない（入力が正しくないときなど） */
  canConfirm?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
};

// 警告の操作を実行する前の確認。環境の色を見出しに出し、本番かどうかが一目で分かるようにする
export default function ConfirmDialog({
  title,
  message,
  environment,
  danger,
  children,
  canConfirm = true,
  onConfirm,
  onCancel,
}: Props) {
  const { t } = useI18n();
  return (
    <div className="modal-overlay" {...overlayClose(onCancel)}>
      <div className="modal narrow" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <span className="modal-title">{title}</span>
          <span
            style={{
              fontSize: 9,
              fontWeight: 700,
              padding: "1px 5px",
              borderRadius: 3,
              color: ENV_COLOR[environment],
              border: `1px solid ${ENV_COLOR[environment]}`,
            }}
          >
            {envLabel(environment)}
          </span>
        </div>
        <p className="confirm-message">{message}</p>
        {children}
        <div className="modal-actions">
          <span className="spacer" />
          <button onClick={onCancel}>{t.common.cancel}</button>
          <button className={danger ? "danger" : "primary"} onClick={onConfirm} disabled={!canConfirm}>
            {t.common.run}
          </button>
        </div>
      </div>
    </div>
  );
}
