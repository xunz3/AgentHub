import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowUpRight } from "lucide-react";
import { getCachedSnapshot, isTauriRuntime, resizeOrbPanel, showMainWindow, subscribeSnapshotUpdates } from "../api";
import { getAgentAccent, getQuotaUsageParts, getRemainingColorClass, StatusDot } from "../components/AgentBadge";
import { formatBalanceAmount, formatCurrencySymbol, formatResetCountdown } from "../utils/format";
import type { AgentQuotaSummary, DashboardSnapshot, QuotaWindow } from "../types";

const states = { running: "运行中", idle: "空闲", error: "异常" };

function Remaining({ item }: { item?: QuotaWindow }) {
  if (!item || !Number.isFinite(item.usedPercent)) {
    return <span className="text-slate-500">—</span>;
  }
  const parts = getQuotaUsageParts(item.usedPercent);
  return (
    <span className={`font-semibold ${getRemainingColorClass(parts.tone)}`}
      title={`${item.label} · ${formatResetCountdown(item.resetsAt)}`}>
      {parts.remainingText}
    </span>
  );
}

// Pair only matching model groups. A missing 5h window must stay blank even
// when the provider returns its weekly window first or omits other models.
function QuotaRows({ quota }: { quota: AgentQuotaSummary }) {
  if (quota.status !== "ok") return null;
  const groups = new Map<string, Map<number, QuotaWindow>>();
  for (const item of quota.windows) {
    // Non-standard durations cannot be reported under a 5h or weekly heading.
    if (item.windowMinutes !== 300 && item.windowMinutes !== 10080) continue;
    const name = item.label.includes("·") ? item.label.split("·")[0].trim() : quota.displayName;
    const windows = groups.get(name) ?? new Map<number, QuotaWindow>();
    windows.set(item.windowMinutes, item);
    groups.set(name, windows);
  }
  const dot = <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${getAgentAccent(quota.agentId).dot}`} />;
  return (
    <>
      {Array.from(groups, ([name, windows]) => (
        <div key={name} className="grid h-[22px] grid-cols-[1fr_54px_54px] items-center text-right">
          <span className="flex min-w-0 items-center gap-1.5 text-slate-200" title={quota.displayName}>
            {dot}<span className="truncate">{name}</span>
          </span>
          <Remaining item={windows.get(300)} />
          <Remaining item={windows.get(10080)} />
        </div>
      ))}
      {quota.balance && (
        <div className="flex h-[22px] items-center gap-1.5">
          {dot}{quota.displayName}
          <span className="ml-auto font-semibold">
            {formatCurrencySymbol(quota.balance.currency)}{formatBalanceAmount(quota.balance.totalBalance)}
          </span>
        </div>
      )}
    </>
  );
}

export function OrbPanel() {
  const content = useRef<HTMLDivElement>(null);
  const [snapshot, setSnapshot] = useState<DashboardSnapshot | null>(null);
  useEffect(() => {
    let active = true;
    const subscription = subscribeSnapshotUpdates((next) => {
      if (active) setSnapshot(next);
    });
    // The main app already polls. Seed late subscribers without making any
    // provider calls, and never overwrite an update with an earlier snapshot.
    void subscription.then(getCachedSnapshot).then((initial) => {
      if (active) setSnapshot((current) => current ?? initial);
    }).catch(console.error);
    return () => {
      active = false;
      void subscription.then((unlisten) => unlisten()).catch(console.error);
    };
  }, []);

  useLayoutEffect(() => {
    if (!isTauriRuntime() || !content.current) return;
    // Measure intrinsic content, not the constrained viewport. This lets the
    // panel grow again when new quotas arrive or it moves off a small screen.
    const observer = new ResizeObserver(([entry]) => {
      void resizeOrbPanel(Math.ceil(entry.target.getBoundingClientRect().height)).catch(console.error);
    });
    observer.observe(content.current);
    return () => observer.disconnect();
  }, []);

  const quotas = snapshot?.quotas.filter((q) => q.status === "ok" && (q.windows.some(w => w.windowMinutes === 300 || w.windowMinutes === 10080) || q.balance)) ?? [];
  const sessions = [...(snapshot?.sessions ?? [])].sort((a, b) =>
    Number(b.status === "running") - Number(a.status === "running") ||
    b.updatedAt.localeCompare(a.updatedAt)
  ).slice(0, 2);

  return (
    <main className="h-full overflow-auto rounded-xl bg-card text-[12px] tabular-nums text-slate-100 ring-1 ring-inset ring-ink/[0.12]">
      <div ref={content} className="min-w-[214px] px-3 py-2">
        <div className="grid h-6 grid-cols-[1fr_54px_54px] items-center text-right text-[11px] text-slate-400">
          <h2 className="text-left font-semibold text-slate-200">剩余额度</h2>
          {quotas.some(q => q.windows.length) && <><span>5 小时</span><span>7 天</span></>}
        </div>
        {quotas.map(q => <QuotaRows key={q.agentId} quota={q} />)}
        {!quotas.length && <p className="py-1 text-slate-400">{snapshot ? "暂无可用额度数据" : "同步中…"}</p>}
        <div className="mt-1.5 flex items-center gap-2 border-t border-ink/[0.09] pt-1.5">
          <h2 className="text-[11px] font-semibold text-slate-200">会话</h2>
          {snapshot && <span className="text-[11px] text-slate-400">{snapshot.runningCount} 运行中</span>}
          <button type="button" title="打开主看板" aria-label="打开主看板"
            onClick={() => void showMainWindow().catch(console.error)}
            className="ml-auto grid h-6 w-6 place-items-center rounded-md text-slate-400 hover:bg-ink/[0.08] hover:text-ink focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-indigo-400/70">
            <ArrowUpRight size={15} />
          </button>
        </div>
        {sessions.map(s => (
          <div key={s.id} className="flex h-6 items-center gap-1.5" title={`${s.agentName} · ${s.title}`}>
            <StatusDot status={s.status} size="xs" />
            <span className="min-w-0 flex-1 truncate">{s.title.trim() || s.agentName}</span>
            <span className={`text-[11px] ${s.status === "running" ? "text-emerald-300" : s.status === "error" ? "text-rose-300" : "text-slate-400"}`}>{states[s.status]}</span>
          </div>
        ))}
        {snapshot && !sessions.length && <p className="py-1 text-slate-400">暂无会话</p>}
      </div>
    </main>
  );
}
