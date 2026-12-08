import type React from "react";

// ダイアログの背景（modal-overlay）のクリックで閉じるための props。
// 押した場所と離した場所の両方が背景のときだけ閉じる。
// 入力欄の文字をドラッグで選んで、ダイアログの外で離すと、ブラウザは背景の click を出す。
// click だけを見て閉じると、文字を選ぼうとしただけでダイアログが閉じてしまう（v0.21.1 で修正）。
// 背景ごとに記録する（重なったダイアログでは、内側の mousedown が外側の背景にも伝わるため）
const pressedOnOverlay = new WeakSet<EventTarget>();

export function overlayClose(onClose: () => void) {
  return {
    onMouseDown: (e: React.MouseEvent) => {
      if (e.target === e.currentTarget) pressedOnOverlay.add(e.currentTarget);
      else pressedOnOverlay.delete(e.currentTarget);
    },
    onClick: (e: React.MouseEvent) => {
      const pressed = pressedOnOverlay.delete(e.currentTarget);
      if (pressed && e.target === e.currentTarget) onClose();
    },
  };
}
