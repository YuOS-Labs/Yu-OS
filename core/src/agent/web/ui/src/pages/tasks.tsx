/**
 * Tasks page. Lists the durable yuosd queue from `/api/tasks`.
 */

import { useCallback, useEffect, useState } from "react";
import { Loader2, RotateCcw, Square } from "lucide-react";

import { api } from "@/lib/api";
import { received, t } from "@/lib/i18n";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

type Task = {
  id: string;
  title?: string;
  status?: string;
  prompt?: string;
  session_id?: string;
  created_at?: string;
  started_at?: string;
  finished_at?: string;
  waiting_on?: string[];
  error?: string;
};

export function TasksPage() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const load = useCallback(async (foreground = true) => {
    if (foreground) {
      setLoading(true);
      setErr(null);
    }
    try {
      const r = await api.get<{ tasks?: Task[] } | Task[]>("/api/tasks");
      setTasks(Array.isArray(r) ? r : r?.tasks || []);
    } catch (e: any) {
      setErr(e?.message || t("Failed to load tasks"));
    } finally {
      if (foreground) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
    const refresh = () => void load(false);
    const timer = window.setInterval(refresh, 3_000);
    window.addEventListener("yuos:notifications-changed", refresh);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("yuos:notifications-changed", refresh);
    };
  }, [load]);

  async function act(id: string, action: "stop" | "resume") {
    setBusy(id);
    try {
      await api.post(`/api/tasks/${id}/${action}`);
      await load(false);
    } catch (e: any) {
      setErr(e?.message || t(action === "stop" ? "Failed to stop" : "Failed to resume"));
    } finally {
      setBusy(null);
    }
  }

  return (
    <div className="flex h-full flex-col gap-4 p-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-xl font-semibold">{t("Tasks")}</h1>
          <p className="text-xs text-muted-foreground">{t("Durable background jobs.")}</p>
        </div>
        <Button variant="outline" size="sm" onClick={() => void load()} disabled={loading}>
          {loading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : t("Refresh")}
        </Button>
      </div>
      {err && <p className="text-sm text-destructive">{err}</p>}
      <Card>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>{t("ID")}</TableHead>
              <TableHead>{t("Title")}</TableHead>
              <TableHead>{t("Status")}</TableHead>
              <TableHead className="text-right">{t("Actions")}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {tasks.length === 0 && !loading ? (
              <TableRow>
                <TableCell colSpan={4} className="text-center text-sm text-muted-foreground">
                  {t("No tasks.")}
                </TableCell>
              </TableRow>
            ) : (
              tasks.map((task) => (
                <TableRow key={task.id}>
                  <TableCell className="font-mono text-xs">{task.id.slice(0, 12)}</TableCell>
                  <TableCell className="text-sm">
                    <div>{task.title || task.prompt || t("Agent task")}</div>
                    {task.error ? (
                      <div className="mt-1 max-w-xl text-xs text-destructive">{task.error}</div>
                    ) : null}
                    {task.status === "waiting_approval" && task.waiting_on?.length ? (
                      <div className="mt-1 text-xs text-amber-600 dark:text-amber-400">
                        {t("Waiting for approval {ids}", { ids: task.waiting_on.join(", ") })}
                      </div>
                    ) : null}
                  </TableCell>
                  <TableCell className="text-xs">
                    <span className={statusClass(task.status)}>{formatStatus(task.status)}</span>
                  </TableCell>
                  <TableCell className="text-right">
                    <div className="flex justify-end gap-1">
                      {isActive(task.status) ? (
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={busy === task.id}
                          onClick={() => act(task.id, "stop")}
                          title={t("Cancel task")}
                        >
                          <Square className="h-3.5 w-3.5" />
                        </Button>
                      ) : (
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={busy === task.id}
                          onClick={() => act(task.id, "resume")}
                          title={t("Retry task")}
                        >
                          <RotateCcw className="h-3.5 w-3.5" />
                        </Button>
                      )}
                    </div>
                  </TableCell>
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </Card>
    </div>
  );
}

function isActive(status?: string) {
  return status === "pending" || status === "running" || status === "waiting_approval";
}

function formatStatus(status?: string) {
  return received((status || "unknown").replace(/_/g, " "));
}

function statusClass(status?: string) {
  if (status === "ok") return "text-emerald-500";
  if (status === "error" || status === "cancelled") return "text-destructive";
  if (status === "waiting_approval") return "text-amber-600 dark:text-amber-400";
  return "text-muted-foreground";
}
