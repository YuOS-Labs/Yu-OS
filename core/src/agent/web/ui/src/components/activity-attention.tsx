import { AlertTriangle, Bell, ShieldCheck } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import type { useActivityAttention } from "@/hooks/use-activities";
import { received, t } from "@/lib/i18n";
import { navigate } from "@/lib/router";

type View = ReturnType<typeof useActivityAttention>;

export function ActivityAttentionPanel({ view }: { view: View }) {
  const attention = view.data;
  return (
    <Card className="min-w-0 gap-4 p-4" aria-label={t("Activity attention")}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 className="text-sm font-medium">{t("Attention")}</h3>
          <p className="text-xs text-muted-foreground">
            {t("Shared task, decision, and notification state. Reading or acknowledging a notification is not consent.")}
          </p>
        </div>
        <Button size="sm" variant="outline" disabled={view.loading}
          onClick={() => void view.refresh()}>{t("Refresh attention")}</Button>
      </div>
      {view.error && <p role="alert" className="text-sm text-destructive">{view.error}</p>}
      {!attention && view.loading && <p className="text-sm text-muted-foreground">{t("Loading attention…")}</p>}
      {attention && (
        <>
          <div className="grid gap-2 text-xs sm:grid-cols-2 xl:grid-cols-5">
            <Count label={t("Queued")} value={attention.counts.queued} />
            <Count label={t("Running")} value={attention.counts.running} />
            <Count label={t("Waiting")} value={attention.counts.waiting} />
            <Count label={t("Failed")} value={attention.counts.failed} />
            <Count label={t("Indeterminate")} value={attention.counts.indeterminate} />
          </div>
          <section className="grid gap-2" aria-label={t("Activity decisions")}>
            <h4 className="flex items-center gap-2 text-sm font-medium">
              <ShieldCheck className="h-4 w-4" /> {t("Decisions ({count})", { count: attention.totals.decisions })}
            </h4>
            {attention.decisions.length === 0 && (
              <p className="text-xs text-muted-foreground">{t("No retained permission decisions need attention.")}</p>
            )}
            {attention.decisions.map((decision) => (
              <div key={`${decision.job_id}:${decision.id}`} className="grid gap-1 rounded-lg border p-3 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium">{decision.verb ?? t("Permission details unavailable")}</span>
                  <span>{received(decision.status)}</span>
                </div>
                <p className="break-words text-muted-foreground">{decision.reason ?? decision.error}</p>
                {decision.review_id && decision.status === "pending" && (
                  <Button size="sm" variant="outline" className="w-fit"
                    onClick={() => navigate("/approvals")}>{t("Open OS reviews")}</Button>
                )}
                {decision.status === "approved" && (
                  <p className="text-muted-foreground">
                    {t("Historical consent only; current authority and execution outcome are checked separately.")}
                  </p>
                )}
              </div>
            ))}
            {attention.has_more.decisions && <p className="text-xs text-muted-foreground">{t("More decisions are retained.")}</p>}
          </section>
          <section className="grid gap-2" aria-label={t("Activity issues")}>
            <h4 className="flex items-center gap-2 text-sm font-medium">
              <AlertTriangle className="h-4 w-4" /> {t("Issues ({count})", { count: attention.totals.issues })}
            </h4>
            {attention.issues.map((issue) => (
              <div key={`${issue.job_id}:${issue.kind}`} className="grid gap-1 rounded-lg border p-3 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium">{issue.title}</span>
                  <span>{received(issue.kind.replace("_", " "))}</span>
                </div>
                <p className="break-words text-muted-foreground">{issue.message}</p>
              </div>
            ))}
            {attention.issues.length === 0 && <p className="text-xs text-muted-foreground">{t("No retained execution issues.")}</p>}
          </section>
          <section className="grid gap-2" aria-label={t("Activity notifications")}>
            <h4 className="flex items-center gap-2 text-sm font-medium">
              <Bell className="h-4 w-4" /> {t("Notifications ({count})", { count: attention.totals.notifications })}
            </h4>
            {attention.notifications.map((notification) => (
              <div key={notification.id} className="grid gap-1 rounded-lg border p-3 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium">{notification.title}</span>
                  <span>{received(notification.state)}</span>
                </div>
                {notification.occurrences > 1 && (
                  <p className="text-muted-foreground">{t("{count} grouped updates", { count: notification.occurrences })}</p>
                )}
                <p className="break-words text-muted-foreground">{notification.body}</p>
              </div>
            ))}
            {attention.notifications.length === 0 && <p className="text-xs text-muted-foreground">{t("No retained task notifications.")}</p>}
          </section>
        </>
      )}
    </Card>
  );
}

function Count({ label, value }: { label: string; value: number }) {
  return <div className="rounded-md border px-3 py-2"><span className="font-medium">{value}</span> {label}</div>;
}
