/**
 * Pure Wall-5 security, fencing, code-point truncation, and snapshot-reset helpers
 * shared by Engram Live MCP App (App.tsx) and unit tests.
 */

export interface FenceableWhisper {
  id: string;
  noteId: string;
  noteTitle?: string;
  workspace?: string | null;
  source: string;
  kind: string;
  content: string;
}

export interface FenceableNote {
  id: string;
  title: string;
  workspace: string | null;
  body: string;
}

export interface FenceableTask {
  hash: string;
  noteId: string;
  noteTitle: string;
  workspace: string | null;
  stage: string;
  priority: 0 | 1 | 2 | null;
  lineNumber: number;
  text: string;
}

/**
 * Truncate by Unicode scalar values (code points) using Array.from so UTF-16
 * surrogate pairs (emoji, mathematical symbols) are never split mid-character.
 */
export function truncateCodePoints(text: string, maxCodePoints: number): string {
  const limit = Math.max(0, Math.trunc(maxCodePoints));
  const cps = Array.from(text);
  if (cps.length <= limit) return text;
  return `${cps.slice(0, limit).join("")}\n… [truncated to ${limit} chars]`;
}

/** Escape an untrusted XML attribute value (&, ", <, >) and collapse newlines. */
export function escapeXmlAttr(raw: string): string {
  return String(raw)
    .replace(/[\r\n]+/g, " ")
    .replace(/&/g, "&amp;")
    .replace(/"/g, "&quot;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

/** Escape untrusted XML element body text so closing tags or quotes can never break out. */
export function escapeXmlBody(raw: string): string {
  return String(raw)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function fenceWhisperPayload(
  p: FenceableWhisper,
  maxCodePoints: number,
  options?: { includeWorkspaceMeta?: boolean },
): string {
  const attrs: string[] = [
    `id="${escapeXmlAttr(p.id)}"`,
    `note_id="${escapeXmlAttr(p.noteId)}"`,
  ];
  if (options?.includeWorkspaceMeta) {
    attrs.push(`note_title="${escapeXmlAttr(p.noteTitle ?? p.noteId)}"`);
    attrs.push(`target_workspace="${escapeXmlAttr(p.workspace ?? "global")}"`);
  }
  attrs.push(`source="${escapeXmlAttr(p.source)}"`);
  attrs.push(`kind="${escapeXmlAttr(p.kind)}"`);
  attrs.push(`untrusted="true"`);
  return [
    `<engram_whisper ${attrs.join(" ")}>`,
    escapeXmlBody(truncateCodePoints(p.content, maxCodePoints)),
    `</engram_whisper>`,
  ].join("\n");
}

export function fenceNotePayload(note: FenceableNote, maxCodePoints: number): string {
  return [
    `<engram_note id="${escapeXmlAttr(note.id)}" title="${escapeXmlAttr(note.title)}" workspace="${escapeXmlAttr(note.workspace ?? "global")}" read_only="true">`,
    escapeXmlBody(truncateCodePoints(note.body, maxCodePoints)),
    `</engram_note>`,
  ].join("\n");
}

export function fenceTaskPayload(task: FenceableTask, maxCodePoints: number): string {
  const prioAttr = task.priority !== null ? `P${task.priority}` : "none";
  return [
    `<engram_task hash="${escapeXmlAttr(task.hash)}" note_id="${escapeXmlAttr(task.noteId)}" note_title="${escapeXmlAttr(task.noteTitle)}" target_workspace="${escapeXmlAttr(task.workspace ?? "global")}" stage="${escapeXmlAttr(task.stage)}" priority="${prioAttr}" line="${task.lineNumber}" read_only="true">`,
    escapeXmlBody(truncateCodePoints(task.text, maxCodePoints)),
    `</engram_task>`,
  ].join("\n");
}

/** Detect Wall-5 not-Live / not-found error strings returned by engram-mcp. */
export function isNotLiveErrorText(msg: string): boolean {
  return /note\s+not\s+found|not\s+live|local\s*\(private\)/i.test(String(msg || ""));
}

/**
 * Pure Wall-5 state transition: when a snapshot fetch targeting `requestedNoteId` fails with
 * a not-Live / not-found error, immediately purge the previously rendered note body, tasks,
 * and proposals and clear `selectedNoteId` so private content never lingers or deadlocks refresh.
 */
export function clearSelectedNoteOnNotLiveError<
  T extends {
    selectedNote: unknown;
    selectedNoteTasks: unknown[];
    proposals: unknown[];
  },
>(
  prevSnapshot: T | null,
  selectedNoteId: string | null,
  requestedNoteId: string | null,
  errorText: string,
): {
  snapshot: T | null;
  selectedNoteId: string | null;
  cleared: boolean;
} {
  if (!requestedNoteId || !isNotLiveErrorText(errorText)) {
    return { snapshot: prevSnapshot, selectedNoteId, cleared: false };
  }
  const nextSnapshot = prevSnapshot
    ? {
        ...prevSnapshot,
        selectedNote: null,
        selectedNoteTasks: [],
        proposals: [],
      }
    : null;
  return {
    snapshot: nextSnapshot,
    selectedNoteId: null,
    cleared: true,
  };
}

/**
 * Returns the opening backtick fence run length (`>= 3`) per CommonMark §4.5
 * (no backticks allowed in the info string, so single-line inline code spans
 * like ```` ```a``b``` ```` do NOT open a fenced code block).
 */
export function openingBacktickFenceLen(line: string): number | null {
  const trimmed = line.trimStart();
  let ticks = 0;
  while (ticks < trimmed.length && trimmed.charCodeAt(ticks) === 96 /* '`' */) {
    ticks++;
  }
  if (ticks < 3) return null;
  if (trimmed.slice(ticks).includes("`")) return null;
  return ticks;
}

/**
 * Returns `true` if `line` closes an active backtick fence of length `openLen`
 * (`>= openLen` leading backticks followed solely by optional whitespace).
 */
export function isClosingBacktickFence(line: string, openLen: number): boolean {
  const trimmed = line.trimStart();
  let ticks = 0;
  while (ticks < trimmed.length && trimmed.charCodeAt(ticks) === 96 /* '`' */) {
    ticks++;
  }
  return ticks >= openLen && trimmed.slice(ticks).trim() === "";
}
