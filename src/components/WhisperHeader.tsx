import React from 'react';
import { api } from '../lib/api';
import { EngramMark, MsAdd, MsClose, MsExpandMore, MsPushPin } from './Icons';

interface WhisperHeaderProps {
  title: string;
  live: boolean;
  pinnedOnTop: boolean;
  pendingProposals: number;
  switcherOpen: boolean;
  onToggleSwitcher: () => void;
  onToggleLive: () => void;
  onTogglePin: () => void;
  onNewNote: () => void;
  onHide: () => void;
}

export const WhisperHeader: React.FC<WhisperHeaderProps> = ({
  title,
  live,
  pinnedOnTop,
  pendingProposals,
  switcherOpen,
  onToggleSwitcher,
  onToggleLive,
  onTogglePin,
  onNewNote,
  onHide,
}) => {
  const handleMouseDown = (e: React.MouseEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest('button, input, a')) return;
    void api.startWindowDrag();
  };

  return (
    <header
      onMouseDown={handleMouseDown}
      className="chrome-bar flex items-center justify-between gap-2 px-3 h-[44px] shrink-0 select-none"
      style={{
        background: 'var(--md-surface-low)',
        borderBottom: '1px solid var(--md-outline-variant)',
      }}
    >
      {/* Left: Drag-friendly container; button hugs logo + slim title text + chevron (capped at 240px) */}
      <div className="flex-1 min-w-0 flex items-center">
        <button
          type="button"
          onClick={onToggleSwitcher}
          data-morphed={switcherOpen ? 'true' : 'false'}
          title={`${title || 'Untitled'} — Switch or search notes (Ctrl+K)`}
          className="m3-chip inline-flex items-center gap-1.5 min-w-0 max-w-[min(100%,240px)] pl-1.5 pr-2 py-1 -ml-1 text-left hover:bg-[var(--md-surface-container)]"
          style={{
            color: 'var(--md-on-surface)',
            background: switcherOpen ? 'var(--md-surface-high)' : undefined,
            borderColor: switcherOpen ? 'var(--md-outline-strong)' : 'transparent',
          }}
        >
          <EngramMark size={18} className="shrink-0" />
          <span className="text-[13px] font-medium tracking-[-0.012em] truncate">
            {title || 'Untitled'}
          </span>
          {pendingProposals > 0 && (
            <span
              className="inline-flex items-center justify-center min-w-[16px] h-[16px] px-1 rounded-full text-[10px] font-semibold shrink-0"
              style={{
                background: 'var(--g-blue-container)',
                color: 'var(--g-blue-ink)',
              }}
              title={`${pendingProposals} pending Antigravity whisper${pendingProposals > 1 ? 's' : ''}`}
            >
              {pendingProposals}
            </span>
          )}
          <MsExpandMore
            size={14}
            className="shrink-0 transition-transform duration-200"
            style={{
              color: 'var(--md-on-surface-muted)',
              transform: switcherOpen ? 'rotate(180deg)' : 'rotate(0deg)',
            }}
          />
        </button>
      </div>

      {/* Right: Calm M3 Expressive controls */}
      <div className="flex items-center gap-1 shrink-0">
        <button
          type="button"
          onClick={onToggleLive}
          data-morphed={live ? 'false' : 'true'}
          title={
            live
              ? 'Live: readable by Antigravity over MCP (Ctrl+Shift+L to make local)'
              : 'Local: private scratch hidden from Antigravity (Ctrl+Shift+L to share live)'
          }
          className="m3-chip flex items-center gap-1.5 px-2.5 h-[26px] text-[11.5px] font-medium"
          style={{
            background: live ? 'var(--g-green-container)' : 'var(--md-surface-container)',
            color: live ? 'var(--g-green-ink)' : 'var(--md-on-surface-muted)',
            borderColor: live ? 'var(--g-green-outline)' : 'var(--md-outline-variant)',
          }}
        >
          <span
            className={`w-[6.5px] h-[6.5px] rounded-full ${live ? 'live-dot-pulse' : ''}`}
            style={{
              background: live ? 'var(--g-green)' : 'var(--md-on-surface-subtle)',
            }}
          />
          <span>{live ? 'Live' : 'Local'}</span>
        </button>

        <button
          type="button"
          onClick={onTogglePin}
          data-active={pinnedOnTop ? 'true' : 'false'}
          title={pinnedOnTop ? 'Unpin from top (Ctrl+Shift+P)' : 'Pin always on top (Ctrl+Shift+P)'}
          aria-label="Pin window on top"
          className="m3-icon-btn"
        >
          <MsPushPin size={14.5} />
        </button>

        <button
          type="button"
          onClick={onNewNote}
          title="New scratch note (Ctrl+N)"
          aria-label="New scratch note"
          className="m3-icon-btn"
        >
          <MsAdd size={16} />
        </button>

        <button
          type="button"
          onClick={onHide}
          title="Hide to system tray (Alt+Shift+N to summon)"
          aria-label="Hide to tray"
          className="m3-icon-btn opacity-75 hover:opacity-100"
        >
          <MsClose size={14.5} />
        </button>
      </div>
    </header>
  );
};
