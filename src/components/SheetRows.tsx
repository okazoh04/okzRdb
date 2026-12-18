import { useLayoutEffect, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { RowEditActions } from "./RowCellEditor";
import { useI18n } from "../i18n";
import { isTruncated } from "../lib/rowDraft";
import type { CellValue } from "../lib/rowDraft";

type Cell = { row: number; col: number };
type Draft = { text: string; isNull: boolean };
type Props = {
  columns: string[];
  rows: CellValue[][];
  keyColumns: string[];
  binaryColumns: string[];
  disabled: boolean;
  onEditing: (editing: boolean) => void;
  canEdit: () => boolean;
  onSave?: (rowIndex: number, column: string, value: string | null) => Promise<boolean>;
  actions?: (rowIndex: number) => ReactNode;
};

// 選択セルだけに textarea を置く。最初の一文字からブラウザの通常入力・貼り付け・IME を使える。
export default function SheetRows({ columns, rows, keyColumns, binaryColumns, disabled, onEditing, canEdit, onSave, actions }: Props) {
  const { t } = useI18n();
  const [active, setActive] = useState<Cell | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const saving = useRef(false);
  const [pending, setPending] = useState(false);

  useLayoutEffect(() => {
    if (input.current) {
      input.current.focus();
      input.current.select();
    }
  }, [active]);

  function change(next: Draft) {
    if (disabled || saving.current || (!draft && !canEdit())) return;
    setDraft(next);
    onEditing(true);
  }

  function cancel() {
    setDraft(null);
    onEditing(false);
    if (active) setActive({ ...active });
  }

  async function move(next: Cell) {
    if (disabled || saving.current) return;
    if (active && draft && onSave) {
      const before = rows[active.row][active.col];
      const after = draft.isNull ? null : draft.text;
      if ((before === null ? null : String(before)) !== after) {
        saving.current = true;
        setPending(true);
        try {
          if (!(await onSave(active.row, columns[active.col], after))) {
            input.current?.focus();
            return;
          }
        } finally {
          saving.current = false;
          setPending(false);
        }
      }
      setDraft(null);
      onEditing(false);
    }
    setActive(next);
  }

  function editExisting(value: CellValue) {
    if (draft) return;
    change({ text: value === null ? "" : String(value), isNull: value === null });
    const el = input.current;
    if (el) el.setSelectionRange(el.value.length, el.value.length);
  }

  function keyDown(e: KeyboardEvent<HTMLTextAreaElement>, cell: Cell, value: CellValue, locked: boolean) {
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === "Escape") {
      e.preventDefault();
      if (!saving.current) cancel();
      return;
    }
    if (e.key === "F2") {
      e.preventDefault();
      if (!locked) editExisting(value);
      return;
    }
    let { row, col } = cell;
    switch (e.key) {
      case "Enter":
        if (draft && e.shiftKey) return; // 既存の複数行入力
        row += e.shiftKey ? -1 : 1;
        break;
      case "Tab": col += e.shiftKey ? -1 : 1; break;
      case "ArrowDown": if (draft) return; row++; break;
      case "ArrowUp": if (draft) return; row--; break;
      case "ArrowLeft": if (draft) return; col--; break;
      case "ArrowRight": if (draft) return; col++; break;
      default: return;
    }
    if (e.key === "Tab" && !draft && (col < 0 || col >= columns.length)) return;
    e.preventDefault();
    void move({
      row: Math.max(0, Math.min(rows.length - 1, row)),
      col: Math.max(0, Math.min(columns.length - 1, col)),
    });
  }

  return <>{rows.map((row, i) => (
    <tr key={i}>
      {actions && <td className="act-col">{actions(i)}</td>}
      {row.map((value, j) => {
        const selected = active?.row === i && active.col === j;
        const locked = !onSave || keyColumns.includes(columns[j]) || binaryColumns.includes(columns[j]) || isTruncated(value);
        const text = value === null ? "" : String(value);
        return (
          <td key={j} className={`sheet-cell${selected ? " selected" : ""}${value === null ? " null" : ""}`}
            title={value === null ? "NULL" : text}
            tabIndex={!disabled && !active && i === 0 && j === 0 ? 0 : -1}
            onFocus={(e) => {
              if (e.target === e.currentTarget && !active && !disabled) setActive({ row: i, col: j });
            }}
            onMouseDown={(e) => { if (!selected && e.button === 0) e.preventDefault(); }}
            onClick={() => { if (!selected) void move({ row: i, col: j }); else if (!draft) input.current?.focus(); }}
            onDoubleClick={() => { if (selected && !locked) editExisting(value); }}
          >
            {!(selected && draft) && (value === null ? "NULL" : text)}
            {selected && <>
              <textarea ref={input} aria-label={columns[j]}
                onCompositionStart={(e) => { if (!locked && !draft) e.currentTarget.classList.remove("armed"); }}
                onCompositionEnd={(e) => { if (!draft) e.currentTarget.classList.add("armed"); }}
                className={draft ? "sheet-input" : "sheet-input armed"}
                readOnly={locked || disabled || pending}
                value={draft ? (draft.isNull ? "" : draft.text) : text}
                rows={Math.min(5, (draft?.text ?? text).split("\n").length)}
                onKeyDown={(e) => keyDown(e, { row: i, col: j }, value, locked)}
                onChange={(e) => change({ text: e.target.value, isNull: false })}
              />
              {draft && <><label className="sheet-null" title={t.table.nullTitle}>
                <input type="checkbox" checked={draft.isNull} disabled={pending}
                  onChange={(e) => change({ ...draft, isNull: e.target.checked })} />NULL
              </label><RowEditActions pending={pending} onSave={() => void move({ row: i, col: j })} onCancel={cancel} /></>}
            </>}
          </td>
        );
      })}
    </tr>
  ))}</>;
}
