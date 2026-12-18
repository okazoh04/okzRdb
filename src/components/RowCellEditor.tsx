import { useI18n } from "../i18n";
import { isTruncated } from "../lib/rowDraft";
import type { CellValue, Field } from "../lib/rowDraft";

type Props = {
  field: Field;
  mode: "insert" | "update";
  /** 元の値（追加のときは null） */
  original: CellValue;
  isKey: boolean;
  isBinary: boolean;
  pending: boolean;
  onChange: (patch: Partial<Field>) => void;
  onSave: () => void;
  onCancel: () => void;
};

// 表の中の入力欄（1 セル分）。テーブル表示とクエリの結果で共通に使う。
// キーの列と切り詰めた値は、既存の行では編集できない。
// バイナリ列は追加でも編集でも触れない（表示の base64 を文字列のまま書くと壊れるため。SQL で編集する）
export default function RowCellEditor({ field, mode, original, isKey, isBinary, pending, onChange, onSave, onCancel }: Props) {
  const { t } = useI18n();
  const isUpdate = mode === "update";
  const locked = isBinary || (isUpdate && (isKey || isTruncated(original)));
  const lockedTitle = isBinary ? t.table.lockedBinary : isTruncated(original) ? t.table.lockedLong : t.table.lockedKey;
  return (
    <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
      <textarea
        rows={Math.min(5, field.value.split("\n").length)}
        value={field.isNull ? "" : field.value}
        disabled={pending || locked}
        placeholder={field.isNull ? t.table.nullLabel : isUpdate || isBinary ? "" : t.table.defaultHint}
        title={locked ? lockedTitle : undefined}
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
          disabled={pending || locked}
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
