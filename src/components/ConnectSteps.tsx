import { useI18n } from "../i18n";
import { DB_KIND_LABEL } from "../types";
import type { ConnectProgress, ConnectStage, ConnectStageStatus, DbKind } from "../types";

function stageIcon(status: ConnectStageStatus | undefined): { char: string; color: string } {
  if (status === "ok") return { char: "✓", color: "var(--green)" };
  if (status === "error") return { char: "✗", color: "var(--red)" };
  if (status === "start") return { char: "…", color: "var(--accent)" };
  return { char: "○", color: "var(--text-muted)" };
}

/**
 * 接続の段階（SSH トンネル → サーバー到達確認 → DB 認証）と、それぞれの状態を 1 行で並べる。
 * okzMongo の ConnectDiagnostics の段階の行と同じ見た目。失敗の原因の文は、呼び出し側が
 * これまでどおりのエラー表示（translateError で訳した文。原因のエラー文を含む）で出す。
 */
export default function ConnectSteps({
  sshEnabled,
  kind,
  progress,
}: {
  sshEnabled: boolean;
  kind: DbKind;
  progress: ConnectProgress;
}) {
  const { t, tpl } = useI18n();
  const stages: ConnectStage[] = sshEnabled ? ["ssh", "tcp", "db"] : ["tcp", "db"];
  const label: Record<ConnectStage, string> = {
    ssh: t.conn.stageSsh,
    tcp: t.conn.stageTcp,
    db: tpl(t.conn.stageDb, { db: DB_KIND_LABEL[kind] }),
  };
  return (
    <div style={{ display: "flex", flexWrap: "wrap", gap: "2px 10px", fontSize: 11 }}>
      {stages.map((stage) => {
        const icon = stageIcon(progress[stage]);
        return (
          <span key={stage} style={{ color: icon.color, display: "flex", alignItems: "center", gap: 3 }}>
            <span>{icon.char}</span>
            <span>{label[stage]}</span>
          </span>
        );
      })}
    </div>
  );
}
