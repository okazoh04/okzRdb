import { useI18n } from "../i18n";
import type { Field } from "../lib/rowDraft";

type Props = {
  field: Field;
  isBinary: boolean;
  pending: boolean;
  onChange: (patch: Partial<Field>) => void;
  onSave: () => void;
  onCancel: () => void;
};

// 新規行の入力欄。未入力の列は DB の既定値に任せる。
export default function RowCellEditor({ field, isBinary, pending, onChange, onSave, onCancel }: Props) {
  const { t } = useI18n();
  return (
    <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
      <textarea
        rows={Math.min(5, field.value.split("\n").length)}
        value={field.isNull ? "" : field.value}
        disabled={pending || isBinary}
        placeholder={field.isNull ? t.table.nullLabel : isBinary ? "" : t.table.defaultHint}
        title={isBinary ? t.table.lockedBinary : undefined}
        onChange={(e) => onChange({ value: e.target.value, isNull: false })}
        onKeyDown={(e) => {
          // 日本語入力の確定の Enter・取り消しの Esc では動かさない
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            onSave();
          }
          if (e.key === "Escape") onCancel();
        }}
        style={{ width: "100%", minWidth: 80, resize: "vertical" }}
      />
      <label title={t.table.nullTitle} style={{ display: "flex", alignItems: "center", gap: 2, flex: "none", fontSize: 10, color: "var(--text-muted)" }}>
        <input
          type="checkbox"
          checked={field.isNull}
          disabled={pending || isBinary}
          onChange={(e) => onChange({ isNull: e.target.checked })}
          style={{ width: 12, height: 12 }}
        />
        NULL
      </label>
    </div>
  );
}

/** 編集開始時だけ、キー列などを飛ばして最初の入力欄に移る。 */
export function focusRowEditor(row: HTMLTableRowElement | null) {
  row?.querySelector<HTMLTextAreaElement>("textarea:enabled")?.focus();
}

/** 編集中の行の操作（保存・取り消し） */
export function RowEditActions({ onSave, onCancel, pending }: { pending: boolean; onSave: () => void; onCancel: () => void }) {
  const { t } = useI18n();
  return (
    <>
      <button disabled={pending} className="row-btn" title={t.table.saveTitle} onClick={onSave} style={{ color: "var(--green)" }}>
        ✔
      </button>
      <button disabled={pending} className="row-btn" title={t.table.cancelTitle} onClick={onCancel}>
        ✕
      </button>
    </>
  );
}
