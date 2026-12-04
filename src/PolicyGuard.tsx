import { createContext, useCallback, useContext, useState } from "react";
import type { ReactNode } from "react";
import { ENV_COLOR, envLabel, opLabel, policyLevel } from "./policy";
import type { OperationKey } from "./policy";
import type { EnvironmentTier } from "./types";
import { useI18n } from "./i18n";

/** ポリシーで判定する操作。detail は確認に添える、その操作の具体的な説明（何をどう変えるか） */
export type GuardRequest = { env: EnvironmentTier; op: OperationKey; detail?: string };

type Pending = GuardRequest & { level: "warn" | "block"; resolve: (ok: boolean) => void };

const GuardContext = createContext<(req: GuardRequest) => Promise<boolean>>(() => Promise.resolve(false));

/** 書き込みの前に呼ぶ。許可なら true、警告なら確認の結果、禁止なら知らせて false */
export const useGuard = () => useContext(GuardContext);

// 環境ポリシーの判定と、警告・禁止のダイアログ（okzMongo の PolicyProvider と同じ見た目）。
// 判定は画面の写し（policy.ts）で行う。禁止はバックエンドでも必ず止める
export function PolicyGuardProvider({ children }: { children: ReactNode }) {
  const { t, tpl } = useI18n();
  const [pending, setPending] = useState<Pending | null>(null);

  const guard = useCallback((req: GuardRequest): Promise<boolean> => {
    const level = policyLevel(req.env, req.op);
    if (level === "allow") return Promise.resolve(true);
    return new Promise<boolean>((resolve) => setPending({ ...req, level, resolve }));
  }, []);

  const close = (ok: boolean) => {
    pending?.resolve(ok);
    setPending(null);
  };

  const vars = pending ? { env: envLabel(pending.env), op: opLabel(pending.op) } : { env: "", op: "" };

  return (
    <GuardContext.Provider value={guard}>
      {children}
      {pending && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 2000,
            background: "rgba(0,0,0,0.6)",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
          }}
          onClick={(e) => {
            if (e.target === e.currentTarget) close(false);
          }}
        >
          <div
            style={{
              background: "var(--bg2)",
              border: `2px solid ${ENV_COLOR[pending.env]}`,
              borderRadius: 8,
              width: 420,
              maxWidth: "90vw",
              padding: 20,
              boxShadow: "0 8px 32px rgba(0,0,0,0.5)",
            }}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                marginBottom: 10,
                color: ENV_COLOR[pending.env],
                fontWeight: 700,
                fontSize: 14,
              }}
            >
              <span>{pending.level === "block" ? "⛔" : "⚠"}</span>
              <span>{pending.level === "block" ? t.policy.blockedTitle : t.policy.warnTitle}</span>
            </div>
            <div style={{ fontSize: 13, color: "var(--text)", marginBottom: pending.detail ? 8 : 16, lineHeight: 1.6 }}>
              {tpl(pending.level === "block" ? t.policy.blocked : t.policy.warnMessage, vars)}
            </div>
            {pending.detail && (
              <div
                style={{
                  fontSize: 12,
                  color: "var(--text-sub)",
                  marginBottom: 16,
                  lineHeight: 1.6,
                  wordBreak: "break-all",
                }}
              >
                {pending.detail}
              </div>
            )}
            <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
              {pending.level === "block" ? (
                <button onClick={() => close(false)}>{t.common.close}</button>
              ) : (
                <>
                  <button onClick={() => close(false)}>{t.common.cancel}</button>
                  <button
                    onClick={() => close(true)}
                    style={{ background: "var(--red)", color: "white", fontWeight: 600 }}
                  >
                    {t.policy.proceed}
                  </button>
                </>
              )}
            </div>
          </div>
        </div>
      )}
    </GuardContext.Provider>
  );
}
