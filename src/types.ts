// Rust 側 (src-tauri/src/state.rs) の構造体と対応させる

/** 接続先の環境区分。操作ポリシーの列を決める */
export type EnvironmentTier = "production" | "staging" | "development";

export interface ConnectionConfig {
  /** 接続ごとの一意 ID（バックエンドで採番） */
  id: string;
  name: string;
  environment: EnvironmentTier;
  host: string;
  port: number;
  username: string;
  /** 平文で持つのは UI 内だけ。保存時は暗号化する（未実装） */
  password: string;
  /** 省略時の既定データベース（空なら指定なし） */
  database: string | null;
  tls: boolean;
  /** null なら直接接続。値があれば SSH トンネル経由（host / port は SSH サーバーから見た DB の位置） */
  ssh: SshConfig | null;
}

export interface SshConfig {
  host: string;
  port: number;
  username: string;
  /** 暗号化して保存される。鍵ファイルを使うときは空でよい */
  password: string;
  /** 鍵ファイルのパス（空ならパスワード認証） */
  keyFile: string;
  /** 初回接続で記録したフィンガープリント。null は未記録 */
  hostKeyFingerprint: string | null;
}

/** サイドバーで選んでいる位置。接続だけ、DB まで、テーブルまで、のいずれか */
export interface Selection {
  connectionId: string;
  database: string | null;
  table: string | null;
}

/** クエリ結果。値は JSON に写像して返す（BLOB は base64 文字列） */
export interface QueryResult {
  columns: string[];
  rows: (string | number | boolean | null)[][];
  /** 変更系クエリの影響行数（SELECT では null） */
  affectedRows: number | null;
  elapsedMs: number;
  /** 行数の上限で打ち切ったか */
  truncated: boolean;
}

/** テーブルの 1 ページ分（閲覧用） */
export interface TablePage {
  columns: string[];
  rows: (string | number | boolean | null)[][];
  total: number;
  offset: number;
  limit: number;
  /** 主キーの列名。空なら行の編集・削除はできない */
  primaryKey: string[];
  /** バイナリ列（BLOB・BINARY・BIT 系）。表示は base64 で、表の中では編集できない */
  binaryColumns: string[];
}

/** インポート・エクスポート・ダンプ・リストアの結果 */
export interface TransferResult {
  tables: number;
  rows: number;
}

/** テーブル以外のオブジェクトの一覧（1 つの DB 分） */
export interface ObjectList {
  views: string[];
  routines: { name: string; kind: "PROCEDURE" | "FUNCTION" }[];
  triggers: string[];
  events: string[];
}

/** DB ごとのオブジェクト件数 */
export interface ObjectCounts {
  views: number;
  routines: number;
  triggers: number;
  events: number;
}

/** サーバーのアカウント（ユーザー@ホスト） */
export interface UserAccount {
  user: string;
  host: string;
}
