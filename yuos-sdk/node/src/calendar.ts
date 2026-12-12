// EventKit-style OS Calendar & Task write surface for Yu OS Apps.

import { DEFAULT_TIMEOUT_MS, yuCallJson } from "./transport";

export interface CreatedCalendarItem {
  created: true;
  kind: "event" | "task";
  id: string;
  title: string;
  object?: unknown;
}

export interface CreateEventInput {
  title: string;
  start: string;
  end?: string;
  description?: string;
  location?: string;
  timeoutMs?: number;
  binary?: string;
}

export interface CreateTaskInput {
  title: string;
  notes?: string;
  due?: string;
  priority?: "high" | "normal" | "low";
  today?: boolean;
  tags?: string;
  timeoutMs?: number;
  binary?: string;
}

function writeItem(
  payload: Record<string, unknown>,
  timeoutMs = DEFAULT_TIMEOUT_MS,
  binary?: string,
): CreatedCalendarItem {
  const encoded = JSON.stringify(payload);
  if (Buffer.byteLength(encoded, "utf8") > 64 * 1024) {
    throw new Error("Calendar write request exceeds 64 KiB");
  }
  return yuCallJson(
    "yu __calendar_write",
    ["__calendar_write"],
    timeoutMs,
    encoded,
    binary,
  ) as CreatedCalendarItem;
}

export function createEvent(input: CreateEventInput): CreatedCalendarItem {
  const payload: Record<string, unknown> = {
    kind: "event",
    title: input.title,
    start: input.start,
  };
  if (input.end !== undefined) payload.end = input.end;
  if (input.description) payload.description = input.description;
  if (input.location) payload.location = input.location;
  return writeItem(payload, input.timeoutMs, input.binary);
}

export function createTask(input: CreateTaskInput): CreatedCalendarItem {
  const payload: Record<string, unknown> = {
    kind: "task",
    title: input.title,
  };
  if (input.notes) payload.description = input.notes;
  if (input.due !== undefined) payload.due = input.due;
  if (input.priority !== undefined) payload.priority = input.priority;
  if (input.today !== undefined) payload.today = input.today;
  if (input.tags !== undefined) payload.tags = input.tags;
  return writeItem(payload, input.timeoutMs, input.binary);
}
