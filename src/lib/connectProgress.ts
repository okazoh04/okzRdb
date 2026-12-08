import { listen } from "@tauri-apps/api/event";
import type { ConnectProgress, ConnectStage, ConnectStageStatus } from "../types";

type ProgressEvent = { token: string; stage: ConnectStage; status: ConnectStageStatus };

/**
 * 接続の段階の知らせ（Rust の connect.rs が出す connect-progress）を受けながら run を実行する。
 * token が一致する知らせだけを onChange に渡す（okzMongo と同じ）。
 */
export async function withConnectProgress<T>(
  token: string,
  onChange: (update: (prev: ConnectProgress) => ConnectProgress) => void,
  run: () => Promise<T>,
): Promise<T> {
  onChange(() => ({}));
  const unlisten = await listen<ProgressEvent>("connect-progress", (e) => {
    if (e.payload.token !== token) return;
    onChange((prev) => ({ ...prev, [e.payload.stage]: e.payload.status }));
  });
  try {
    return await run();
  } finally {
    unlisten();
  }
}
