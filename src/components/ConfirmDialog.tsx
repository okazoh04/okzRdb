import type { EnvironmentTier } from "../types";
import { ENV_COLOR, ENV_LABEL } from "../policy";

type Props = {
  title: string;
  message: string;
  environment: EnvironmentTier;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
};

// 警告の操作を実行する前の確認。環境の色を見出しに出し、本番かどうかが一目で分かるようにする
export default function ConfirmDialog({ title, message, environment, danger, onConfirm, onCancel }: Props) {
  return (
    <div className="modal-overlay" onClick={onCancel}>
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
            {ENV_LABEL[environment]}
          </span>
        </div>
        <p className="confirm-message">{message}</p>
        <div className="modal-actions">
          <span className="spacer" />
          <button onClick={onCancel}>キャンセル</button>
          <button className={danger ? "danger" : "primary"} onClick={onConfirm}>
            実行
          </button>
        </div>
      </div>
    </div>
  );
}
