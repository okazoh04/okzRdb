// WHERE の入力欄の補完（候補のドロップダウン）。操作と見た目は okzMongo の useContentAssist に合わせる。
// 候補の生成は whereAssist.ts、ここではキー操作と表示を受け持つ
import { useEffect, useRef, useState } from "react";
import type { ChangeEvent, KeyboardEvent, ReactNode } from "react";
import getCaretCoordinates from "textarea-caret";
import type { DbKind } from "../types";
import { applyCandidate, buildCandidates } from "./whereAssist";
import type { Candidate } from "./whereAssist";

const DROPDOWN_MAX_HEIGHT = 200;

type Options = { columns: string[]; kind: DbKind; setValue: (v: string) => void };

export function useWhereAssist({ columns, kind, setValue }: Options) {
  const ref = useRef<HTMLInputElement>(null);
  const activeRef = useRef<HTMLDivElement>(null);
  const [candidates, setCandidates] = useState<Candidate[]>([]);
  const [idx, setIdx] = useState(0);
  const [pos, setPos] = useState({ top: 0, left: 0 });

  // 選択中の候補が見えるようにスクロールする
  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: "nearest" });
  }, [idx, candidates]);

  const close = () => setCandidates([]);

  function update(el: HTMLInputElement, force: boolean) {
    const caret = el.selectionStart ?? el.value.length;
    const { token, list } = buildCandidates(el.value, caret, columns, kind, force);
    setCandidates(list);
    setIdx(0);
    if (list.length === 0) return;
    const rect = el.getBoundingClientRect();
    const at = getCaretCoordinates(el, caret - token.length);
    setPos({ top: rect.bottom + 2, left: Math.max(rect.left, rect.left + at.left - el.scrollLeft) });
  }

  function apply(cand: Candidate) {
    const el = ref.current;
    if (!el) return;
    const caret = el.selectionStart ?? el.value.length;
    const { token } = buildCandidates(el.value, caret, columns, kind, true);
    const r = applyCandidate(el.value, caret, token, cand);
    setValue(r.text);
    close();
    setTimeout(() => {
      el.focus();
      el.setSelectionRange(r.caret, r.caret);
    }, 0);
  }

  /** onChange から呼ぶ。値の反映と候補の更新をまとめて行う */
  function onInput(e: ChangeEvent<HTMLInputElement>) {
    setValue(e.target.value);
    update(e.target, false);
  }

  /** onKeyDown の先頭で呼ぶ。補完が処理したキーなら true（呼び出し側は何もしない） */
  function onKeyDown(e: KeyboardEvent<HTMLInputElement>): boolean {
    // 日本語入力の変換中のキー（確定の Enter など）には触れない
    if (e.nativeEvent.isComposing) return true;
    if (e.key === " " && e.ctrlKey) {
      e.preventDefault();
      update(e.currentTarget, true);
      return true;
    }
    if (candidates.length === 0) return false;
    switch (e.key) {
      case "ArrowDown":
        setIdx((i) => Math.min(i + 1, candidates.length - 1));
        break;
      case "ArrowUp":
        setIdx((i) => Math.max(i - 1, 0));
        break;
      case "Tab":
      case "Enter":
        // Ctrl+Enter は候補を使わずに検索する
        if (e.ctrlKey || e.metaKey) {
          close();
          return false;
        }
        apply(candidates[idx]);
        break;
      case "Escape":
        e.stopPropagation();
        close();
        break;
      case "ArrowLeft":
      case "ArrowRight":
      case "Home":
      case "End":
        // カーソルが動くと置き換える語が変わるので閉じる
        close();
        return false;
      default:
        return false;
    }
    e.preventDefault();
    return true;
  }

  const dropdown: ReactNode = candidates.length > 0 && (
    <div className="assist-list" dir="ltr" style={{ top: pos.top, left: pos.left, maxHeight: DROPDOWN_MAX_HEIGHT }}>
      {candidates.map((c, i) => (
        <div
          key={`${c.column ? "c" : "k"}:${c.label}`}
          ref={i === idx ? activeRef : undefined}
          className={`assist-item${i === idx ? " active" : ""}${c.column ? " column" : ""}`}
          onMouseDown={(e) => {
            e.preventDefault();
            apply(c);
          }}
        >
          {c.label}
        </div>
      ))}
    </div>
  );

  return { ref, onInput, onKeyDown, close, dropdown };
}
