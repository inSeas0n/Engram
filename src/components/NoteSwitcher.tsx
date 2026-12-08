import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  formatCountdownBadge,
  getLiveUntilRemainingMs,
  isEffectivelyLive,
} from '../lib/live';
import type { NoteSummary } from '../types';
import { MsAdd, MsDelete, MsSearch } from './Icons';

interface NoteSwitcherProps {
  open: boolean;
  activeId: string | null;
  activeWorkspace: string | null;
  notes: NoteSummary[];
  nowMs: number;
  query: string;
  liveOnly: boolean;
  onQueryChange: (q: string) => void;
  onToggleLiveOnly: () => void;
  onSelect: (id: string) => void;
  onCreateNew: () => void;
  onDelete: (id: string) => void;
  onClose: () => void;
}

export const NoteSwitcher: React.FC<NoteSwitcherProps> = ({
  open,
  activeId,
  activeWorkspace,
  notes,
  nowMs,
  query,
  liveOnly,
  onQueryChange,
  onToggleLiveOnly,
  onSelect,
  onCreateNew,
  onDelete,
  onClose,
}) => {
  const inputRef = useRef<HTMLInputElement>(null);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  const grouped = useMemo(() => {
    const ws = activeWorkspace?.trim().toLowerCase() || '';
    if (!ws || query.trim().length > 0) {
      return {
        workspaceItems: [] as NoteSummary[],
        recentItems: notes,
        flat: notes,
      };
    }
    const workspaceItems = notes.filter(
      (n) => (n.workspace?.trim().toLowerCase() || '') === ws,
    );
    const recentItems = notes.filter(
      (n) => (n.workspace?.trim().toLowerCase() || '') !== ws,
    );
    return {
      workspaceItems,
      recentItems,
      flat: [...workspaceItems, ...recentItems],
    };
  }, [notes, activeWorkspace, query]);

  useEffect(() => {
    if (open) {
      setSelectedIndex(0);
      setConfirmDeleteId(null);
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }, [open]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query, liveOnly, notes.length]);

  if (!open) return null;

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setSelectedIndex((prev) =>
        grouped.flat.length === 0 ? 0 : (prev + 1) % grouped.flat.length,
      );
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      setSelectedIndex((prev) =>
        grouped.flat.length === 0
          ? 0
          : (prev - 1 + grouped.flat.length) % grouped.flat.length,
      );
      return;
    }
    if (e.key === 'Enter') {
      e.preventDefault();
      const target = grouped.flat[selectedIndex];
      if (target) {
        onSelect(target.id);
      } else {
        onCreateNew();
      }
    }
  };

  const renderRow = (note: NoteSummary, flatIdx: number) => {
    const isFocused = flatIdx === selectedIndex;
    const isActive = note.id === activeId;
    const isConfirming = confirmDeleteId === note.id;
    const effectiveLive = isEffectivelyLive(note, nowMs);
    const remainingMs = !note.live ? getLiveUntilRemainingMs(note.liveUntil, nowMs) : 0;

    return (
      <div
        key={note.id}
        onMouseEnter={() => setSelectedIndex(flatIdx)}
        onClick={() => onSelect(note.id)}
        className="group flex items-center justify-between gap-2 px-3 py-2.5 rounded-[14px] cursor-pointer transition-colors"
        style={{
          background: isActive
            ? 'var(--g-blue-container)'
            : isFocused
              ? 'var(--md-surface-container)'
              : 'transparent',
        }}
      >
        <div className="min-w-0 flex-1 space-y-0.5">
          <div className="flex items-center gap-2 min-w-0">
            <span
              className="w-[7px] h-[7px] rounded-full shrink-0"
              style={{
                background: effectiveLive ? 'var(--g-green)' : 'var(--md-on-surface-subtle)',
              }}
              title={
                note.live
                  ? 'Live'
                  : remainingMs > 0
                    ? `Live (${formatCountdownBadge(remainingMs)})`
                    : 'Local'
              }
            />
            <span
              className="text-[13px] truncate"
              style={{
                color: isActive ? 'var(--g-blue-ink)' : 'var(--md-on-surface)',
                fontWeight: isActive ? 600 : 500,
              }}
            >
              {note.title || 'Untitled'}
            </span>
            {remainingMs > 0 && (
              <span
                className="px-1.5 py-[0.5px] rounded-full text-[9.5px] font-semibold shrink-0"
                style={{
                  fontFamily: 'var(--font-mono)',
                  background: 'var(--g-green-container)',
                  color: 'var(--g-green-ink)',
                }}
              >
                {formatCountdownBadge(remainingMs)}
              </span>
            )}
            {note.pendingProposals > 0 && (
              <span
                className="px-1.5 py-[0.5px] rounded-full text-[10px] font-semibold shrink-0"
                style={{
                  background: isActive ? 'var(--md-surface)' : 'var(--g-blue-container)',
                  color: 'var(--g-blue-ink)',
                }}
              >
                {note.pendingProposals}
              </span>
            )}
          </div>
          <div
            className="flex items-center gap-1.5 text-[11px] truncate pl-[15px]"
            style={{ color: 'var(--md-on-surface-muted)' }}
          >
            {note.workspace && (
              <span
                className="px-1.5 py-[0.5px] rounded-md text-[10px] shrink-0"
                style={{
                  fontFamily: 'var(--font-mono)',
                  background: 'var(--md-surface-container)',
                  color: 'var(--md-on-surface-variant)',
                }}
              >
                {note.workspace}
              </span>
            )}
            <span className="truncate">{note.preview || formatRelative(note.updated)}</span>
            <span className="shrink-0 opacity-75">· {formatRelative(note.updated)}</span>
          </div>
        </div>

        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            if (isConfirming) {
              onDelete(note.id);
              setConfirmDeleteId(null);
            } else {
              setConfirmDeleteId(note.id);
            }
          }}
          className={`m3-chip px-1.5 py-1 transition-opacity shrink-0 ${
            isConfirming ? 'opacity-100' : 'opacity-0 group-hover:opacity-80 hover:!opacity-100'
          }`}
          style={{
            background: isConfirming ? 'var(--g-red-container)' : 'transparent',
            color: isConfirming ? 'var(--g-red-ink)' : 'var(--md-on-surface-muted)',
            borderColor: isConfirming ? 'var(--g-red-outline)' : 'transparent',
          }}
          title={isConfirming ? 'Click again to delete note' : 'Delete note'}
        >
          {isConfirming ? (
            <span className="text-[11px] font-semibold px-1">Delete?</span>
          ) : (
            <MsDelete size={13.5} />
          )}
        </button>
      </div>
    );
  };

  let runningIndex = 0;

  return (
    <div
      className="absolute inset-0 z-30 flex flex-col pt-[48px] px-2.5 pb-2.5"
      style={{
        background: 'var(--md-scrim)',
        backdropFilter: 'blur(3px)',
      }}
      onClick={onClose}
    >
      <div
        className="flex flex-col rounded-[20px] overflow-hidden max-h-[84%]"
        style={{
          background: 'var(--md-surface-lowest)',
          border: '1px solid var(--md-outline-variant)',
          boxShadow: 'var(--md-elevation-sheet)',
        }}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleKeyDown}
      >
        {/* M3 Search Header */}
        <div
          className="flex items-center gap-2 px-3.5 py-2.5"
          style={{ borderBottom: '1px solid var(--md-outline-variant)' }}
        >
          <MsSearch size={15} style={{ color: 'var(--md-on-surface-muted)' }} className="shrink-0" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => onQueryChange(e.target.value)}
            placeholder="Search notes (FTS5)…"
            className="flex-1 min-w-0 bg-transparent border-0 outline-none text-[13px]"
            style={{ color: 'var(--md-on-surface)' }}
          />
          <button
            type="button"
            onClick={onToggleLiveOnly}
            data-morphed={liveOnly ? 'true' : 'false'}
            className="m3-chip px-2.5 py-0.5 text-[11px] font-medium shrink-0"
            style={{
              background: liveOnly ? 'var(--g-green-container)' : 'var(--md-surface-container)',
              color: liveOnly ? 'var(--g-green-ink)' : 'var(--md-on-surface-muted)',
              borderColor: liveOnly ? 'var(--g-green-outline)' : 'var(--md-outline-variant)',
            }}
            title="Filter to Live notes only"
          >
            {liveOnly ? '● Live' : 'All'}
          </button>
        </div>

        {/* Grouped Note Results */}
        <div className="flex-1 overflow-y-auto slim-scroll p-2 space-y-2.5">
          {grouped.workspaceItems.length > 0 && (
            <div className="space-y-1">
              <div
                className="px-3 pt-1 pb-0.5 text-[10.5px] font-semibold uppercase tracking-[0.06em]"
                style={{ color: 'var(--md-on-surface-muted)' }}
              >
                {activeWorkspace}
              </div>
              {grouped.workspaceItems.map((note) => renderRow(note, runningIndex++))}
            </div>
          )}

          {grouped.recentItems.length > 0 && (
            <div className="space-y-1">
              {grouped.workspaceItems.length > 0 && (
                <div
                  className="px-3 pt-1 pb-0.5 text-[10.5px] font-semibold uppercase tracking-[0.06em]"
                  style={{ color: 'var(--md-on-surface-muted)' }}
                >
                  Recent
                </div>
              )}
              {grouped.recentItems.map((note) => renderRow(note, runningIndex++))}
            </div>
          )}

          {grouped.flat.length === 0 && (
            <div
              className="px-3 py-7 text-center text-[12.5px]"
              style={{ color: 'var(--md-on-surface-muted)' }}
            >
              No matching notes.
            </div>
          )}
        </div>

        {/* Quick Create Footer */}
        <div
          className="px-2.5 py-2 flex items-center justify-between"
          style={{
            background: 'var(--md-surface-low)',
            borderTop: '1px solid var(--md-outline-variant)',
          }}
        >
          <button
            type="button"
            onClick={onCreateNew}
            className="m3-chip inline-flex items-center gap-1.5 px-2.5 py-1 text-[12px] font-medium"
            style={{
              background: 'var(--g-blue-container)',
              color: 'var(--g-blue-ink)',
            }}
          >
            <MsAdd size={14} />
            <span>New note</span>
          </button>
          <span
            className="text-[10.5px] pr-1"
            style={{ fontFamily: 'var(--font-mono)', color: 'var(--md-on-surface-subtle)' }}
          >
            ↑↓ · Enter · Esc
          </span>
        </div>
      </div>
    </div>
  );
};

function formatRelative(iso: string): string {
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return '';
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return 'now';
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h`;
  return `${Math.floor(diffSec / 86400)}d`;
}
