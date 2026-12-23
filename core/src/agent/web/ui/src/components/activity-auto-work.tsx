import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import type { useActivityAutoWork } from "@/hooks/use-activities";
import { autoWorkApi, type WorkDraft } from "@/lib/activity-auto-work";
import { received, rich, t } from "@/lib/i18n";

export function ActivityAutoWorkPanel({ activityId, ownerUid, active, editable, disabled, view, mutate }: {
  activityId: string; ownerUid: number; active: boolean; editable: boolean; disabled: boolean;
  view: ReturnType<typeof useActivityAutoWork>;
  mutate: (action: () => Promise<unknown>, notice: string) => Promise<boolean>;
}) {
  const [form, setForm] = useState<WorkDraft | null>(null);
  const [revision, setRevision] = useState<string | null>(null);
  const [review, setReview] = useState(false);
  const [nextTask, setNextTask] = useState("");
  const [reviewNote, setReviewNote] = useState("");
  const [stepDraft, setStepDraft] = useState<{
    activity: string; id: string; revision: string; task: string; retry: boolean; note: string;
  } | null>(null);
  const step = stepDraft?.activity === activityId ? stepDraft : null;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, [activityId]);
  const work = view.data?.work;
  const error = view.error || (work && work.owner_uid !== ownerUid ? t("Automatic-work owner does not match this Activity.") : null);
  const blocked = disabled || !!error || !view.data;
  const needsReview = work?.phase === "review" || work?.phase === "held";
  const inFlight = !!work?.current || !!work?.parallel?.running.size;
  async function change(action: () => Promise<unknown>, notice: string) {
    if (await mutate(action, notice) && mounted.current) {
      setForm(null); setReview(false);
      setStepDraft(null);
    }
  }
  return (
    <Card role="region" aria-label={t("Activity automatic work")} className="min-w-0 gap-3 p-4">
      <div className="flex items-center justify-between gap-3">
        <h3 className="text-sm font-medium">{t("Automatic work")}</h3>
        <Button size="sm" variant="outline" disabled={disabled || view.loading} onClick={() => void view.refresh()}>{t("Refresh automatic work")}</Button>
      </div>
      <p className="text-xs text-muted-foreground">
        {t("Explicitly enabled, bounded segments run through the existing daemon and Job queue. A finished segment can continue immediately or wait for its configured time/event. Finite execution limits, ordinary permissions, approvals and budgets still apply.")}
      </p>
      <p className="text-xs text-muted-foreground">
        {t("Handoffs, completed-step labels and artifact references are caller reports, not verified effects. Goal completion still requires your confirmation. Stopping progression does not cancel an existing Job.")}
      </p>
      {error ? <p role="alert" className="text-destructive">{error} {t("Refresh before changing work.")}</p> : !view.data ? (
        <p className="text-sm text-muted-foreground">{t("Loading automatic work...")}</p>
      ) : work ? (
        <>
          <p className="text-sm">
            {work.enabled ? t("Automatic progression enabled") : t("Automatic progression stopped")} · {work.phase === "running" ? t("Job in flight") : received(work.phase)}
            {" · "}{t("Revision {revision}", { revision: work.revision })}
          </p>
          {work.message && <p className="whitespace-pre-wrap break-words text-sm">{work.message}</p>}
          <p className="whitespace-pre-wrap break-words text-sm">{t("Next task: {task}", { task: work.next_task })}</p>
          {work.next_wake_at && <p className="text-xs">{rich("Next waiting check: {time}", {
            time: <time dateTime={work.next_wake_at}>{work.next_wake_at}</time>,
          })}</p>}
          {work.current && <a className="text-sm underline" href={`#/tasks/${encodeURIComponent(work.current.job_id)}`}>{t("Inspect current Job")}</a>}
          {work.parallel && (
            <div className="grid gap-2 border-t pt-3">
              <a className="text-sm underline" href={`#/tasks/${encodeURIComponent(work.parallel.parent_job_id)}`}>{t("Parent Job")}</a>
              <ul className="grid gap-2 border-l pl-3">
                {work.parallel.tasks.map((task) => {
                  const finished = work.parallel?.finished.get(task.id);
                  const running = work.parallel?.running.get(task.id);
                  const job = finished ?? running;
                  const instruction = work.parallel?.edits.get(task.id) ?? task.task;
                  const done = finished?.outcome === "reported" && finished.checkpoint?.next.kind === "done";
                  const ready = task.after.every((id) => work.parallel?.finished.get(id)?.checkpoint?.next.kind === "done"
                    && work.parallel.finished.get(id)?.outcome === "reported");
                  const retry = !!finished && !done && !work.enabled && work.phase === "held" && !inFlight && active && ready;
                  const next = finished?.checkpoint?.next;
                  const reason = finished?.message ? received(finished.message)
                    : next?.kind === "blocked" || next?.kind === "review" ? next.reason : null;
                  return <li key={task.id} className="whitespace-pre-wrap break-words text-sm">
                    <div>{instruction}</div>
                    <div className="text-xs text-muted-foreground">
                      {task.id} · {work.parallel?.retry_task === task.id ? t("Retry requested") : finished ? done
                        ? t("Reported done") : t("Needs review") : running ? t("In flight") : !work.enabled ? t("Stopped") : ready ? t("Ready") : t("Waiting for dependencies")}
                      {task.after.length ? ` · ${t("After {tasks}", { tasks: task.after.join(", ") })}` : ""}
                    </div>
                    {reason && <p className="text-xs">{reason}</p>}
                    {job && <a className="text-xs underline" href={`#/tasks/${encodeURIComponent(job.job_id)}`}>{t("Inspect Job")}</a>}
                    {(retry || (editable && !finished && !running)) && (
                      <Button size="sm" variant="ghost" disabled={blocked || !!form || review || !!step} onClick={() =>
                        setStepDraft({ activity: activityId, id: task.id, revision: work.revision,
                          task: retry ? "" : instruction, retry, note: "" })
                      }>{retry ? t("Inspect and retry this step") : t("Edit pending step")}</Button>
                    )}
                  </li>;
                })}
              </ul>
            </div>
          )}
          {work.last_checkpoint?.checkpoint && (
            <div className="grid gap-2 border-t pt-3">
              <h4 className="text-sm font-medium">{t("Latest reported handoff")}</h4>
              <p className="whitespace-pre-wrap break-words text-sm">{work.last_checkpoint.checkpoint.summary}</p>
              {work.last_checkpoint.checkpoint.completed_steps.map((step, index) => <p key={index} className="text-xs">{t("Reported step: {step}", { step })}</p>)}
              {work.last_checkpoint.checkpoint.artifacts.map((reference) => <code key={reference} className="break-all text-xs">{reference}</code>)}
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            {work.enabled ? (
              <Button size="sm" variant="outline" disabled={blocked || !!form || review || !!step}
                onClick={() => void change(() => autoWorkApi.enabled(activityId, ownerUid, work.revision, false), t("Automatic progression stopped; any current Job is unchanged."))}>
                {t("Stop automatic progression")}
              </Button>
            ) : needsReview ? (
              <Button size="sm" disabled={blocked || !active || inFlight || !!form || review || !!step} onClick={() => {
                setRevision(work.revision); setNextTask(""); setReviewNote(""); setReview(true);
              }}>{t("Review and resume work")}</Button>
            ) : (
              <Button size="sm" disabled={blocked || !active || inFlight || !!form || review || !!step}
                onClick={() => void change(() => autoWorkApi.enabled(activityId, ownerUid, work.revision, true), t("Automatic progression explicitly enabled."))}>
                {t("Start automatic work")}
              </Button>
            )}
          </div>
        </>
      ) : <p className="text-sm text-muted-foreground">{t("Automatic progression is not configured or enabled.")}</p>}
      {!form && !review && !step && (
        <Button className="w-fit" size="sm" variant="outline"
          disabled={blocked || !editable || inFlight || needsReview}
          onClick={() => {
            setRevision(work?.revision ?? null);
            setForm(work?.config ?? { task: "", check_interval_secs: 3600, wake_event: null });
          }}>{work ? t("Edit automatic work") : t("Configure automatic work")}</Button>
      )}
      {step && (
        <form className="grid gap-3 border-t pt-3" onSubmit={(event) => {
          event.preventDefault();
          if (blocked) return;
          if (step.retry) {
            void change(
              () => autoWorkApi.enabled(activityId, ownerUid, step.revision, true, step.task, step.note, step.id),
              t("Retry requested for this step only. Previous evidence is retained."),
            );
          } else {
            void change(() => autoWorkApi.edit(activityId, ownerUid, step.revision, step.id, step.task), t("Pending step updated."));
          }
        }}>
          <p className="text-sm font-medium">{t(step.retry ? "Recover subtask: {id}" : "Edit subtask: {id}", { id: step.id })}</p>
          {step.retry && <p className="text-xs">{t("Inspect the previous result and external state before retrying. Do not repeat an effect whose result is uncertain.")}</p>}
          <label className="grid gap-1 text-sm">{t("Step instruction")}
            <Textarea value={step.task} maxLength={2048} disabled={disabled} onChange={(event) => setStepDraft({ ...step, task: event.target.value })} />
          </label>
          {step.retry && <label className="grid gap-1 text-sm">{t("What you inspected")}
            <Textarea value={step.note} maxLength={2048} disabled={disabled} onChange={(event) => setStepDraft({ ...step, note: event.target.value })} />
          </label>}
          <div className="flex gap-2">
            <Button type="submit" disabled={blocked || !step.task.trim() || (step.retry && !step.note.trim())}>
              {step.retry ? t("Retry only this step") : t("Save step")}
            </Button>
            <Button type="button" variant="outline" disabled={disabled} onClick={() => setStepDraft(null)}>{t("Discard")}</Button>
          </div>
        </form>
      )}
      {form && (
        <form className="grid gap-3 border-t pt-3" onSubmit={(event) => {
          event.preventDefault();
          if (!blocked) void change(() => autoWorkApi.set(activityId, ownerUid, revision, form), t("Automatic work configured, initially stopped."));
        }}>
          <p className="text-xs">{t("Editing revision {revision}. Conflicts retain this draft; refresh never rebases it.", { revision: revision ?? t("new") })}</p>
          <label className="grid gap-1 text-sm">{t("Owner task")}
            <Textarea value={form.task} maxLength={8192} disabled={disabled} onChange={(event) => setForm({ ...form, task: event.target.value })} />
          </label>
          <label className="grid gap-1 text-sm">{t("Waiting-check interval (seconds, default one hour)")}
            <Input type="number" min={60} max={86400} step={1} value={form.check_interval_secs} disabled={disabled}
              onChange={(event) => setForm({ ...form, check_interval_secs: Number(event.target.value) })} />
          </label>
          <label className="grid gap-1 text-sm">{t("Optional existing event source")}
            <Input value={form.wake_event?.source ?? ""} disabled={disabled} onChange={(event) => setForm({
              ...form, wake_event: event.target.value || form.wake_event?.event_type
                ? { source: event.target.value, event_type: form.wake_event?.event_type ?? "" } : null,
            })} />
          </label>
          <label className="grid gap-1 text-sm">{t("Optional existing event type")}
            <Input value={form.wake_event?.event_type ?? ""} disabled={disabled} onChange={(event) => setForm({
              ...form, wake_event: event.target.value || form.wake_event?.source
                ? { source: form.wake_event?.source ?? "", event_type: event.target.value } : null,
            })} />
          </label>
          <p className="text-xs text-muted-foreground">{t("Use an actual producer and both event fields. This does not install a watcher or grant access.")}</p>
          <div className="flex gap-2">
            <Button type="submit" disabled={blocked || !form.task.trim()}>{t("Save stopped configuration")}</Button>
            <Button type="button" variant="outline" disabled={disabled} onClick={() => setForm(null)}>{t("Discard work draft")}</Button>
          </div>
        </form>
      )}
      {review && revision && (
        <form className="grid gap-3 border-t pt-3" onSubmit={(event) => {
          event.preventDefault();
          if (!blocked) void change(() => autoWorkApi.enabled(activityId, ownerUid, revision, true, nextTask, reviewNote), t("Inspected work explicitly resumed with a new next task."));
        }}>
          <p className="text-xs">{t("Inspect the prior Job and external state. Uncertain effects are not replayed automatically. Reviewing does not verify them.")}</p>
          <label className="grid gap-1 text-sm">{t("Safe next task")}
            <Textarea aria-label={t("Safe next task")} placeholder={t("Safe next task after inspection")} value={nextTask} maxLength={8192}
              disabled={disabled} onChange={(event) => setNextTask(event.target.value)} />
          </label>
          <label className="grid gap-1 text-sm">{t("Work review note")}
            <Textarea aria-label={t("Work review note")} placeholder={t("What you inspected")} value={reviewNote} maxLength={2048}
              disabled={disabled} onChange={(event) => setReviewNote(event.target.value)} />
          </label>
          <div className="flex gap-2">
            <Button type="submit" disabled={blocked || !nextTask.trim() || !reviewNote.trim()}>{t("Resume inspected work")}</Button>
            <Button type="button" variant="outline" disabled={disabled} onClick={() => setReview(false)}>{t("Keep stopped")}</Button>
          </div>
        </form>
      )}
      <p className="text-xs text-muted-foreground">
        {rich("If starting requires scheduler permission, review the exact request in {approvals} and explicitly start again.", {
          approvals: <a href="#/approvals" className="underline">{t("Approvals")}</a>,
        })}
      </p>
    </Card>
  );
}
