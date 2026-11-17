import type { EnvironmentTier } from "../types";
import { ENV_LABEL } from "./ConnectionForm";

type Props = {
  title: string;
  message: string;
  environment: EnvironmentTier;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
};

// 「警告」の操作を実行する前の確認。環境の色を見出しに出し、本番かどうかが一目で分かるようにする
export default function ConfirmDialog({ title, message, environment, danger, onConfirm, onCancel }: Props) {
  return (
    <div className="modal-overlay" onMouseDown={onCancel}>
      <div className="modal confirm" onMouseDown={(e) => e.stopPropagation()}>
        <div className="modal-title">
          <span className={`env-badge ${environment}`}>{ENV_LABEL[environment]}</span> {title}
        </div>
        <p className="confirm-message">{message}</p>
        <div className="modal-actions">
          <span className="spacer" />
          <button className="ghost" onClick={onCancel}>
            キャンセル
          </button>
          <button className={danger ? "danger" : "primary"} onClick={onConfirm}>
            実行
          </button>
        </div>
      </div>
    </div>
  );
}
