import React from 'react';
import type { Proposal, ProposalKind } from '../types';
import {
  MsAutoAwesome,
  MsCheck,
  MsChecklist,
  MsCleanup,
  MsClose,
  MsLink,
  MsTitle,
} from './Icons';

interface WhisperProposalsProps {
  proposals: Proposal[];
  busyId: string | null;
  onAccept: (proposalId: string) => void;
  onDismiss: (proposalId: string) => void;
}

interface KindTheme {
  label: string;
  bg: string;
  ink: string;
  outline: string;
  pillBg: string;
  icon: React.FC<{ size?: number; className?: string; style?: React.CSSProperties }>;
  isAi?: boolean;
}

const KIND_THEMES: Record<ProposalKind, KindTheme> = {
  insight: {
    label: 'Insight',
    bg: 'var(--md-surface-low)',
    ink: 'var(--g-blue-ink)',
    outline: 'var(--g-blue-outline)',
    pillBg: 'var(--g-blue-container)',
    icon: MsAutoAwesome,
    isAi: true,
  },
  task: {
    label: 'Task',
    bg: 'var(--md-surface-low)',
    ink: 'var(--g-green-ink)',
    outline: 'var(--g-green-outline)',
    pillBg: 'var(--g-green-container)',
    icon: MsChecklist,
  },
  link: {
    label: 'Link',
    bg: 'var(--md-surface-low)',
    ink: 'var(--g-blue-ink)',
    outline: 'var(--g-blue-outline)',
    pillBg: 'var(--g-blue-container)',
    icon: MsLink,
  },
  cleanup: {
    label: 'Cleanup',
    bg: 'var(--md-surface-low)',
    ink: 'var(--g-yellow-ink)',
    outline: 'var(--g-yellow-outline)',
    pillBg: 'var(--g-yellow-container)',
    icon: MsCleanup,
  },
  title: {
    label: 'Title',
    bg: 'var(--md-surface-low)',
    ink: 'var(--g-violet-ink)',
    outline: 'var(--g-violet-outline)',
    pillBg: 'var(--g-violet-container)',
    icon: MsTitle,
  },
};

export const WhisperProposals: React.FC<WhisperProposalsProps> = ({
  proposals,
  busyId,
  onAccept,
  onDismiss,
}) => {
  if (proposals.length === 0) return null;

  return (
    <section
      aria-label="Antigravity margin whispers"
      className="mt-6 pt-3.5 space-y-2.5"
      style={{ borderTop: '1px solid var(--md-outline-variant)' }}
    >
      <div className="flex items-center justify-between px-0.5">
        <span
          className="text-[11px] font-semibold uppercase tracking-[0.06em]"
          style={{ color: 'var(--md-on-surface-muted)' }}
        >
          Margin Whispers
        </span>
        <span
          className="text-[11px] font-medium"
          style={{ color: 'var(--md-on-surface-subtle)' }}
        >
          {proposals.length} pending
        </span>
      </div>

      {proposals.map((prop) => {
        const isCurrentBusy = busyId === prop.id;
        const disabled = busyId !== null;
        const theme = KIND_THEMES[prop.kind] ?? KIND_THEMES.insight;
        const Icon = theme.icon;

        return (
          <div
            key={prop.id}
            className={`rounded-[16px] px-3.5 py-3 space-y-2 transition-opacity ${
              theme.isAi ? 'whisper-card-ai' : ''
            }`}
            style={{
              background: theme.bg,
              border: theme.isAi ? '1px solid transparent' : `1px solid ${theme.outline}`,
              opacity: isCurrentBusy ? 0.58 : disabled ? 0.8 : 1,
            }}
          >
            <div className="flex items-center justify-between gap-2 text-[11.5px]">
              <div className="flex items-center gap-1.5 min-w-0">
                <span
                  className="inline-flex items-center justify-center w-5 h-5 rounded-full shrink-0"
                  style={{ background: theme.pillBg, color: theme.ink }}
                >
                  <Icon size={12} />
                </span>
                <span className="font-medium truncate" style={{ color: 'var(--md-on-surface)' }}>
                  {prop.source}
                </span>
              </div>

              <span
                className="px-2 py-[1px] rounded-full text-[10.5px] font-medium shrink-0"
                style={{
                  background: theme.pillBg,
                  color: theme.ink,
                }}
              >
                {theme.label}
              </span>
            </div>

            <p
              className="text-[12.5px] leading-[1.56] whitespace-pre-wrap m-0"
              style={{ color: 'var(--md-on-surface-variant)' }}
            >
              {prop.content}
            </p>

            <div className="flex items-center justify-end gap-1.5 pt-0.5">
              <button
                type="button"
                disabled={disabled}
                onClick={() => onDismiss(prop.id)}
                className="m3-chip inline-flex items-center gap-1 px-2.5 py-[3px] text-[11.5px] font-medium"
                style={{
                  background: 'transparent',
                  color: 'var(--md-on-surface-muted)',
                }}
                title="Dismiss suggestion"
              >
                <MsClose size={12} />
                <span>Dismiss</span>
              </button>
              <button
                type="button"
                disabled={disabled}
                onClick={() => onAccept(prop.id)}
                className="m3-chip inline-flex items-center gap-1 px-3 py-[3px] text-[11.5px] font-medium"
                style={{
                  background: theme.pillBg,
                  color: theme.ink,
                  borderColor: theme.outline,
                }}
                title="Fold this suggestion into your Markdown note"
              >
                <MsCheck size={12.5} />
                <span>Accept</span>
              </button>
            </div>
          </div>
        );
      })}
    </section>
  );
};
