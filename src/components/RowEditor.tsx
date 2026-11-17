import { useState } from "react";

export type CellValue = string | number | boolean | null;

type Field = { value: string; isNull: boolean; touched: boolean };

type Props = {
  mode: "insert" | "update";
  columns: string[];
  primaryKey: string[];
  /** 更新時の元の行（列名順と同じ並び） */
  initial: CellValue[] | null;
  onSubmit: (values: Record<string, string | null>) => void;
  onCancel: () => void;
};

// 行の追加・編集フォーム。
// 追加では、触った列だけを送る（触らない列は DB の既定値に任せる）。
// 編集では、元の値から変えた列だけを送る。主キーの列は編集できない
export default function RowEditor({ mode, columns, primaryKey, initial, onSubmit, onCancel }: Props) {
  const [fields, setFields] = useState<Field[]>(() =>
    columns.map((_, i) => {
      const v = initial ? initial[i] : null;
      return { value: v === null || v === undefined ? "" : String(v), isNull: v === null, touched: false };
    }),
  );

  const update = (i: number, patch: Partial<Field>) =>
    setFields((fs) => fs.map((f, j) => (j === i ? { ...f, ...patch, touched: true } : f)));

  function collect(): Record<string, string | null> {
    const out: Record<string, string | null> = {};
    columns.forEach((col, i) => {
      const f = fields[i];
      if (mode === "insert") {
        if (!f.touched) return;
        out[col] = f.isNull ? null : f.value;
        return;
      }
      if (primaryKey.includes(col)) return;
      const original = initial ? initial[i] : null;
      const next = f.isNull ? null : f.value;
      const before = original === null || original === undefined ? null : String(original);
      if (next !== before) out[col] = next;
    });
    return out;
  }

  return (
    <div className="modal-overlay" onClick={onCancel}>
      <div className="modal wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head"><span className="modal-title">{mode === "insert" ? "行を追加" : "行を編集"}</span></div>

        <div className="row-fields">
          {columns.map((col, i) => {
            const isKey = primaryKey.includes(col);
            const f = fields[i];
            return (
              <div className="field" key={col}>
                <span className="field-label" title={isKey ? "主キー" : undefined}>
                  {isKey ? "🔑 " : ""}
                  {col}
                </span>
                <input
                  value={f.isNull ? "" : f.value}
                  disabled={f.isNull || (mode === "update" && isKey)}
                  placeholder={f.isNull ? "NULL" : mode === "insert" ? "（未入力なら既定値）" : ""}
                  onChange={(e) => update(i, { value: e.target.value, isNull: false })}
                />
                <label className="null-toggle">
                  <input
                    type="checkbox"
                    checked={f.isNull}
                    disabled={mode === "update" && isKey}
                    onChange={(e) => update(i, { isNull: e.target.checked })}
                  />
                  NULL
                </label>
              </div>
            );
          })}
        </div>

        <div className="modal-actions">
          <span className="spacer" />
          <button className="ghost" onClick={onCancel}>
            キャンセル
          </button>
          <button
            className="primary"
            onClick={() => {
              const values = collect();
              if (mode === "update" && Object.keys(values).length === 0) {
                onCancel();
                return;
              }
              onSubmit(values);
            }}
          >
            保存
          </button>
        </div>
      </div>
    </div>
  );
}
