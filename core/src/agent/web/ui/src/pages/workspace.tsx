/** A Workspace's chats, files, memory and instructions. */

import { FileText, Folder, StickyNote, X } from "lucide-react";
import { useCallback, useEffect, useState, type ReactNode } from "react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { api } from "@/lib/api";
import { language, t } from "@/lib/i18n";
import { readMemoryEntry, type MemoryEntry } from "@/lib/memory";
import { navigate } from "@/lib/router";
import { sessionTime, sessionTitle, useSpaces } from "@/lib/spaces";
import {
  learnedFacts,
  learnedNote,
  NOTES_APP,
  noteTitles,
  workspaceApi,
  type Workspace,
  type WorkspaceAction,
  type WorkspaceView,
} from "@/lib/workspaces";

type Change = WorkspaceAction extends infer Action
  ? Action extends { expected_revision: string }
    ? Omit<Action, "id" | "expected_revision">
    : never
  : never;

const TABS = { Chats: t("Chats"), Files: t("Files"), Memory: t("Memory"), Instructions: t("Instructions") };

export function WorkspaceDetails({ workspace }: { workspace: Workspace }) {
  const { id } = workspace;
  const { save } = useSpaces();
  const [view, setView] = useState<WorkspaceView | null>(null);
  const [learned, setLearned] = useState<MemoryEntry | null>(null);
  const [notes, setNotes] = useState(new Map<string, string>());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    workspaceApi.get(id).then(
      (next) => !cancelled && setView(next),
      (failure) => !cancelled && setError(failure.message),
    );
    // A Workspace Yu has learned nothing in has no note yet.
    api.post("/api/memory/read", { reference: learnedNote(id) }).then(
      (entry) => !cancelled && setLearned(readMemoryEntry(entry)),
      () => {},
    );
    return () => {
      cancelled = true;
    };
  }, [id, workspace.revision]);

  const hasNotes = !!view?.objects.some((member) => member.object.app_id === NOTES_APP);
  useEffect(() => {
    if (hasNotes) noteTitles().then(setNotes, () => {});
  }, [id, hasNotes]);

  const run = useCallback(async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
      return true;
    } catch (failure: any) {
      setError(failure?.message || t("Request failed"));
      return false;
    } finally {
      setBusy(false);
    }
  }, []);

  if (!view) return error && <p role="alert" className="text-sm text-destructive">{error}</p>;

  const change = (request: Change) =>
    run(async () => {
      const updated = await workspaceApi.control({
        ...request,
        id,
        expected_revision: view.workspace.revision,
      } as WorkspaceAction);
      setView(updated);
      save(updated.workspace);
    });
  const forgetLearned = (line: number) =>
    run(async () => {
      if (!learned) return;
      const content = learned.content.split("\n").filter((_, index) => index !== line).join("\n");
      const { name } = learnedNote(id);
      setLearned(
        readMemoryEntry(await api.post("/api/memory/update", { name, revision: learned.revision, content })),
      );
    });

  return (
    <Tabs defaultValue="Chats" className="gap-0">
      <TabsList className="h-auto w-full justify-start gap-6 rounded-none border-b bg-transparent p-0">
        {Object.entries(TABS).map(([tab, label]) => (
          <TabsTrigger
            key={tab}
            value={tab}
            className="-mb-px h-10 flex-none rounded-none border-0 border-b-2 border-transparent bg-transparent px-0 text-muted-foreground shadow-none data-[state=active]:border-foreground data-[state=active]:bg-transparent data-[state=active]:text-foreground data-[state=active]:shadow-none dark:data-[state=active]:border-foreground dark:data-[state=active]:bg-transparent"
          >
            {label}
          </TabsTrigger>
        ))}
      </TabsList>
      {error && <p role="alert" className="pt-3 text-sm text-destructive">{error}</p>}
      <TabsContent value="Chats">
        <Chats workspace={id} />
      </TabsContent>
      <TabsContent value="Files">
        <AddLine label="/home/…" busy={busy} onAdd={(path) => change({ action: "tag", path })} />
        {view.tags.map((tag) => (
          <Row
            key={tag.id}
            icon={tag.kind === "directory" ? <Folder className="h-4 w-4" /> : <FileText className="h-4 w-4" />}
            title={tag.path.split("/").pop()!}
            detail={tag.path}
            remove={() => change({ action: "untag", tag_id: tag.id })}
            busy={busy}
          />
        ))}
        {view.objects.map((member) => {
          const isNote = member.object.app_id === NOTES_APP;
          return (
            <Row
              key={member.id}
              icon={isNote ? <StickyNote className="h-4 w-4" /> : <FileText className="h-4 w-4" />}
              title={isNote ? notes.get(member.object.object_id) || t("Note") : member.object.object_id}
              detail={isNote ? t("Notes") : member.object.app_id}
              remove={() => change({ action: "detach_object", member_id: member.id })}
              busy={busy}
            />
          );
        })}
      </TabsContent>
      <TabsContent value="Memory">
        <AddLine
          label={t("Add something to remember")}
          busy={busy}
          onAdd={(text) =>
            change({ action: "put_note", note: { title: Array.from(text).slice(0, 60).join(""), content: text } })
          }
        />
        {view.notes.map((note) => (
          <Row
            key={note.id}
            title={note.content.startsWith(note.title) ? note.content : `${note.title}\n${note.content}`}
            detail={note.updated_at.slice(0, 10)}
            remove={() => change({ action: "forget_note", note_id: note.id })}
            busy={busy}
          />
        ))}
        {learned &&
          learnedFacts(learned.content).map((fact) => (
            <Row
              key={`learned-${fact.line}`}
              title={fact.text}
              detail={fact.date}
              remove={() => forgetLearned(fact.line)}
              busy={busy}
            />
          ))}
      </TabsContent>
      <TabsContent value="Instructions">
        <Instructions
          saved={view.workspace.context}
          busy={busy}
          onSave={(context) =>
            change({
              action: "update",
              draft: { name: view.workspace.name, description: view.workspace.description, context },
            })
          }
        />
      </TabsContent>
    </Tabs>
  );
}

function Chats({ workspace }: { workspace: string }) {
  const { sessions } = useSpaces();
  return sessions
    .filter((session) => session.workspace_id === workspace)
    .sort((left, right) => sessionTime(right) - sessionTime(left))
    .map((session) => (
      <button
        key={session.id}
        type="button"
        className="flex w-full items-center gap-4 border-b px-2 py-3 text-left text-sm hover:bg-muted/50"
        onClick={() => navigate(`/chat/${session.id}`)}
      >
        <span className="min-w-0 flex-1 truncate">{sessionTitle(session)}</span>
        <span className="shrink-0 text-xs text-muted-foreground">
          {new Date(sessionTime(session)).toLocaleDateString(language, { month: "short", day: "numeric" })}
        </span>
      </button>
    ));
}

function AddLine({
  label,
  busy,
  onAdd,
}: {
  label: string;
  busy: boolean;
  onAdd: (value: string) => Promise<boolean>;
}) {
  const [value, setValue] = useState("");
  const text = value.trim();
  return (
    <form
      className="flex gap-2 py-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (text && !busy) void onAdd(text).then((added) => added && setValue(""));
      }}
    >
      <Input aria-label={label} placeholder={label} value={value} onChange={(event) => setValue(event.target.value)} />
      <Button type="submit" variant="outline" disabled={!text || busy}>
        {t("Add")}
      </Button>
    </form>
  );
}

function Row({
  icon,
  title,
  detail,
  remove,
  busy,
}: {
  icon?: ReactNode;
  title: string;
  detail: string;
  remove: () => void;
  busy: boolean;
}) {
  return (
    <div className="group flex items-start gap-3 border-b px-2 py-3 text-sm">
      {icon && <span className="mt-0.5 text-muted-foreground">{icon}</span>}
      <div className="min-w-0 flex-1">
        <p className="whitespace-pre-wrap break-words">{title}</p>
        <p className="break-all text-xs text-muted-foreground">{detail}</p>
      </div>
      <button
        type="button"
        aria-label={t("Remove {name}", { name: title })}
        className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
        disabled={busy}
        onClick={remove}
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

function Instructions({
  saved,
  busy,
  onSave,
}: {
  saved: string;
  busy: boolean;
  onSave: (context: string) => void;
}) {
  const [context, setContext] = useState(saved);
  return (
    <div className="grid justify-items-end gap-3 py-4">
      <Textarea
        aria-label={t("Instructions")}
        placeholder={t("How should Yu work in this workspace?")}
        className="min-h-40"
        value={context}
        onChange={(event) => setContext(event.target.value)}
      />
      <Button disabled={busy || context === saved} onClick={() => onSave(context)}>
        {t("Save")}
      </Button>
    </div>
  );
}
