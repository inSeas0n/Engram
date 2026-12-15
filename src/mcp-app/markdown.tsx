import React from "react";
import { isClosingBacktickFence, openingBacktickFenceLen } from "./helpers";
import { normalizeLocalFileUri } from "./uri";

export { isClosingBacktickFence, normalizeLocalFileUri, openingBacktickFenceLen };

export interface LinkHandlers {
  onOpenFile: (fileUri: string, displayLabel: string) => void;
  onOpenWebUrl?: (url: string) => void;
}

export interface InlineTaskMeta {
  hash: string;
  lineNumber: number;
  stage: "needle" | "implement" | "certify" | "untagged";
  priority: 0 | 1 | 2 | null;
  needleStatus: "pending" | "accepted" | "dismissed" | null;
  runStatus: "pending" | "accepted" | "dismissed" | null;
}

export interface InlineTaskHandlers<T extends InlineTaskMeta = InlineTaskMeta> {
  taskByLine: Map<number, T>;
  canLaunch: boolean;
  canAttach: boolean;
  launchingKey: string | null;
  launchedKeys: Record<string, { mode: "needle" | "run"; conversationId?: string }>;
  onNeedleTest: (task: T) => void;
  onRunTask: (task: T) => void;
  onAttachTask: (task: T) => void;
  onInspectVerdict?: (task: T, status: "pending" | "accepted" | "dismissed") => void;
}

export function extractFileUris(text: string): Array<{ uri: string; label: string }> {
  const seen = new Set<string>();
  const out: Array<{ uri: string; label: string }> = [];
  const re = /(file:\/\/\/?[A-Za-z]:\/[^\s)\]`"']+|[A-Za-z]:\\[^\s)\]`"']+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    const uri = normalizeLocalFileUri(m[1]);
    if (uri && !seen.has(uri)) {
      seen.add(uri);
      const clean = uri.replace(/^file:\/\/\//, "");
      const parts = clean.split("/");
      const label = parts.length > 2 ? `…/${parts.slice(-2).join("/")}` : clean;
      out.push({ uri, label });
      if (out.length >= 6) break;
    }
  }
  return out;
}

const INLINE_TOKEN_RE =
  /(`[^`]+`|\[[^\]]+\]\((?:file:\/\/\/?[^\s)]+|https?:\/\/[^\s)]+)\)|file:\/\/\/?[A-Za-z]:\/[^\s)\]`"']+|[A-Za-z]:\\[^\s)\]`"']+|https?:\/\/[^\s)\]`"']+)/g;

export function renderInlineText(text: string, handlers: LinkHandlers): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  let lastIdx = 0;
  let match: RegExpExecArray | null;
  let key = 0;
  INLINE_TOKEN_RE.lastIndex = 0;

  while ((match = INLINE_TOKEN_RE.exec(text)) !== null) {
    if (match.index > lastIdx) {
      nodes.push(text.slice(lastIdx, match.index));
    }
    const token = match[0];
    if (token.startsWith("`") && token.endsWith("`") && token.length >= 2) {
      const inner = token.slice(1, -1);
      const maybeUri = normalizeLocalFileUri(inner);
      if (maybeUri) {
        nodes.push(
          <button
            key={key++}
            type="button"
            className="eg-file-chip"
            title={`Open in side pane: ${maybeUri}`}
            onClick={() => handlers.onOpenFile(maybeUri, inner)}
          >
            {inner}
          </button>,
        );
      } else {
        nodes.push(<code key={key++}>{inner}</code>);
      }
    } else if (token.startsWith("[")) {
      const mLink = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(token);
      if (mLink) {
        const [, label, href] = mLink;
        const fileUri = normalizeLocalFileUri(href);
        if (fileUri) {
          nodes.push(
            <button
              key={key++}
              type="button"
              className="eg-file-chip"
              title={`Open in side pane: ${fileUri}`}
              onClick={() => handlers.onOpenFile(fileUri, label)}
            >
              {label}
            </button>,
          );
        } else if (/^https?:\/\//i.test(href) && handlers.onOpenWebUrl) {
          nodes.push(
            <button
              key={key++}
              type="button"
              className="eg-file-chip"
              title={href}
              onClick={() => handlers.onOpenWebUrl?.(href)}
            >
              {label}
            </button>,
          );
        } else {
          nodes.push(label);
        }
      } else {
        nodes.push(token);
      }
    } else if (/^https?:\/\//i.test(token)) {
      if (handlers.onOpenWebUrl) {
        nodes.push(
          <button
            key={key++}
            type="button"
            className="eg-file-chip"
            title={token}
            onClick={() => handlers.onOpenWebUrl?.(token)}
          >
            {token}
          </button>,
        );
      } else {
        nodes.push(token);
      }
    } else {
      const fileUri = normalizeLocalFileUri(token);
      if (fileUri) {
        nodes.push(
          <button
            key={key++}
            type="button"
            className="eg-file-chip"
            title={`Open in side pane: ${fileUri}`}
            onClick={() => handlers.onOpenFile(fileUri, token)}
          >
            {token}
          </button>,
        );
      } else {
        nodes.push(token);
      }
    }
    lastIdx = match.index + token.length;
  }
  if (lastIdx < text.length) {
    nodes.push(text.slice(lastIdx));
  }
  return nodes;
}

/**
 * Pure React Markdown renderer with ZERO dangerouslySetInnerHTML.
 * Safely renders headings, fenced code blocks, blockquotes, lists/checklists, and paragraphs.
 */
export function SafeMarkdown<T extends InlineTaskMeta = InlineTaskMeta>({
  body,
  handlers,
  inlineTasks,
}: {
  body: string;
  handlers: LinkHandlers;
  inlineTasks?: InlineTaskHandlers<T>;
}) {
  const lines = body.replace(/\r\n/g, "\n").split("\n");
  const blocks: React.ReactNode[] = [];
  let i = 0;
  let key = 0;

  while (i < lines.length) {
    const line = lines[i];
    const fenceLen = openingBacktickFenceLen(line);
    if (fenceLen !== null) {
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !isClosingBacktickFence(lines[i], fenceLen)) {
        codeLines.push(lines[i]);
        i++;
      }
      if (i < lines.length) i++;
      blocks.push(
        <pre key={key++}>
          <code>{codeLines.join("\n")}</code>
        </pre>,
      );
      continue;
    }

    if (line.trim() === "") {
      i++;
      continue;
    }

    if (/^#{1,3}\s+/.test(line)) {
      const level = line.startsWith("### ") ? 3 : line.startsWith("## ") ? 2 : 1;
      const content = line.replace(/^#{1,3}\s+/, "");
      if (level === 1) blocks.push(<h1 key={key++}>{renderInlineText(content, handlers)}</h1>);
      else if (level === 2) blocks.push(<h2 key={key++}>{renderInlineText(content, handlers)}</h2>);
      else blocks.push(<h3 key={key++}>{renderInlineText(content, handlers)}</h3>);
      i++;
      continue;
    }

    if (line.trimStart().startsWith("> ")) {
      const quoteLines: string[] = [];
      while (i < lines.length && lines[i].trimStart().startsWith("> ")) {
        quoteLines.push(lines[i].trimStart().slice(2));
        i++;
      }
      blocks.push(
        <blockquote key={key++}>
          {renderInlineText(quoteLines.join(" "), handlers)}
        </blockquote>,
      );
      continue;
    }

    if (/^\s*[-*]\s+/.test(line)) {
      const items: React.ReactNode[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        const rawItem = lines[i].replace(/^\s*[-*]\s+/, "");
        const checkMatch = /^\[( |x|X)\]\s+(.*)$/.exec(rawItem);
        if (checkMatch) {
          const checked = checkMatch[1].toLowerCase() === "x";
          const taskMeta = !checked ? inlineTasks?.taskByLine.get(i + 1) : undefined;
          const launched = taskMeta ? inlineTasks?.launchedKeys[taskMeta.hash] : undefined;
          const busy = taskMeta ? inlineTasks?.launchingKey === taskMeta.hash : false;
          items.push(
            <li key={i} style={{ listStyle: "none", marginLeft: "-14px" }}>
              <div className="eg-inline-task">
                <span className="eg-inline-task-main">
                  <span aria-hidden="true" style={{ marginRight: "6px" }}>
                    {checked ? "☑" : "☐"}
                  </span>
                  <span
                    style={
                      checked
                        ? { textDecoration: "line-through", opacity: 0.65 }
                        : undefined
                    }
                  >
                    {renderInlineText(checkMatch[2], handlers)}
                  </span>
                </span>
                {taskMeta && inlineTasks && (
                  <span className="eg-inline-task-actions">
                    {taskMeta.needleStatus && (
                      <button
                        type="button"
                        className={`eg-pill ${taskMeta.needleStatus === "pending" ? "eg-pill-warn" : "eg-pill-ok"}`}
                        style={{ cursor: "pointer" }}
                        title="Jump to matching Needle verdict whisper"
                        onClick={() =>
                          inlineTasks.onInspectVerdict?.(taskMeta, taskMeta.needleStatus!)
                        }
                      >
                        Needle: {taskMeta.needleStatus}
                      </button>
                    )}
                    {taskMeta.runStatus && (
                      <button
                        type="button"
                        className={`eg-pill ${taskMeta.runStatus === "pending" ? "eg-pill-info" : "eg-pill-ok"}`}
                        style={{ cursor: "pointer" }}
                        title="Jump to matching Run report whisper"
                        onClick={() =>
                          inlineTasks.onInspectVerdict?.(taskMeta, taskMeta.runStatus!)
                        }
                      >
                        Run: {taskMeta.runStatus}
                      </button>
                    )}
                    {launched && (
                      <span
                        className="eg-pill eg-pill-ok"
                        title={
                          launched.conversationId
                            ? `Launched (${launched.conversationId})`
                            : "Launched in background chat"
                        }
                      >
                        Launched ↗
                      </span>
                    )}
                    {inlineTasks.canLaunch && (
                      <>
                        <button
                          type="button"
                          className="eg-btn eg-btn-xs eg-btn-warn"
                          disabled={busy}
                          title="Launch read-only background Needle-Test chat"
                          onClick={() => inlineTasks.onNeedleTest(taskMeta)}
                        >
                          Needle ↗
                        </button>
                        <button
                          type="button"
                          className="eg-btn eg-btn-xs eg-btn-primary"
                          disabled={busy}
                          title="Launch stage-aware background chat"
                          onClick={() => inlineTasks.onRunTask(taskMeta)}
                        >
                          Run ↗
                        </button>
                      </>
                    )}
                    {inlineTasks.canAttach && (
                      <button
                        type="button"
                        className="eg-btn eg-btn-xs"
                        title="Attach task as context pill"
                        onClick={() => inlineTasks.onAttachTask(taskMeta)}
                      >
                        + Pill
                      </button>
                    )}
                  </span>
                )}
              </div>
            </li>,
          );
        } else {
          items.push(<li key={i}>{renderInlineText(rawItem, handlers)}</li>);
        }
        i++;
      }
      blocks.push(<ul key={key++}>{items}</ul>);
      continue;
    }

    const paraLines: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() !== "" &&
      openingBacktickFenceLen(lines[i]) === null &&
      !/^#{1,3}\s+/.test(lines[i]) &&
      !lines[i].trimStart().startsWith("> ") &&
      !/^\s*[-*]\s+/.test(lines[i])
    ) {
      paraLines.push(lines[i]);
      i++;
    }
    blocks.push(<p key={key++}>{renderInlineText(paraLines.join(" "), handlers)}</p>);
  }

  return <div className="eg-md">{blocks}</div>;
}
