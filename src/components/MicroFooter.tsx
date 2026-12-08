import React, { useEffect, useRef, useState } from 'react';
import type { FontPairing, OpticalDensity, ReadingPrefs, ThemeMode } from '../types';
import { MsAutoMode, MsDarkMode, MsLightMode } from './Icons';

interface MicroFooterProps {
  workspace: string | null;
  saving: boolean;
  zenMode: boolean;
  themeMode: ThemeMode;
  prefs: ReadingPrefs;
  aaOpen: boolean;
  onSetAaOpen: (open: boolean) => void;
  onSaveWorkspace: (workspace: string | null) => void;
  onSetThemeMode: (mode: ThemeMode) => void;
  onUpdatePrefs: (patch: Partial<ReadingPrefs>) => void;
  onToggleZen: () => void;
}

export const MicroFooter: React.FC<MicroFooterProps> = ({
  workspace,
  saving,
  zenMode,
  themeMode,
  prefs,
  aaOpen,
  onSetAaOpen,
  onSaveWorkspace,
  onSetThemeMode,
  onUpdatePrefs,
  onToggleZen,
}) => {
  const [editingWs, setEditingWs] = useState(false);
  const [draftWs, setDraftWs] = useState(workspace ?? '');
  const inputRef = useRef<HTMLInputElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setDraftWs(workspace ?? '');
  }, [workspace]);

  useEffect(() => {
    if (editingWs) {
      requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    }
  }, [editingWs]);

  // Close Aa comfort popover on outside click or Escape
  useEffect(() => {
    if (!aaOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
        onSetAaOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onSetAaOpen(false);
      }
    };
    document.addEventListener('mousedown', onPointerDown);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('mousedown', onPointerDown);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [aaOpen, onSetAaOpen]);

  const commitWorkspace = () => {
    const clean = draftWs.trim();
    setEditingWs(false);
    if (clean !== (workspace ?? '')) {
      onSaveWorkspace(clean.length > 0 ? clean : null);
    }
  };

  const ThemeIcon =
    themeMode === 'dark' ? MsDarkMode : themeMode === 'light' ? MsLightMode : MsAutoMode;

  return (
    <footer
      className="chrome-bar relative flex items-center justify-between gap-2 px-3 h-[36px] shrink-0 text-[11.5px] select-none"
      style={{
        background: 'var(--md-surface-low)',
        borderTop: '1px solid var(--md-outline-variant)',
        color: 'var(--md-on-surface-muted)',
      }}
    >
      {/* Left: Editable Workspace Pill + Save Telemetry */}
      <div className="flex items-center gap-2 min-w-0">
        {editingWs ? (
          <input
            ref={inputRef}
            type="text"
            value={draftWs}
            onChange={(e) => setDraftWs(e.target.value)}
            onBlur={commitWorkspace}
            onKeyDown={(e) => {
              if (e.key === 'Enter') commitWorkspace();
              if (e.key === 'Escape') {
                setDraftWs(workspace ?? '');
                setEditingWs(false);
              }
            }}
            placeholder="workspace…"
            className="w-28 px-2 py-0.5 rounded-full text-[11px] outline-none"
            style={{
              fontFamily: 'var(--font-mono)',
              background: 'var(--md-surface)',
              color: 'var(--md-on-surface)',
              border: '1px solid var(--g-blue-ink)',
            }}
          />
        ) : (
          <button
            type="button"
            onClick={() => setEditingWs(true)}
            title="Click to tag this note with an Antigravity workspace"
            className="m3-chip truncate max-w-[132px] px-2 py-[2px] -ml-1 text-[11px]"
            style={{
              fontFamily: 'var(--font-mono)',
              background: workspace ? 'var(--md-surface-container)' : 'transparent',
              color: workspace ? 'var(--md-on-surface-variant)' : 'var(--md-on-surface-subtle)',
              borderColor: workspace ? 'var(--md-outline-variant)' : 'transparent',
            }}
          >
            {workspace ? workspace : 'Global'}
          </button>
        )}

        <span className="inline-flex items-center gap-1.5 text-[11px] shrink-0">
          <span
            className="w-[5.5px] h-[5.5px] rounded-full"
            style={{
              background: saving ? 'var(--g-blue)' : 'var(--g-green)',
              opacity: saving ? 0.95 : 0.7,
            }}
          />
          <span style={{ color: 'var(--md-on-surface-subtle)' }}>
            {saving ? 'Saving…' : 'Saved'}
          </span>
        </span>
      </div>

      {/* Right: Ctrl+K hint, Tucked Aa Reading Comfort Popover, Zen toggle */}
      <div className="flex items-center gap-1 shrink-0" ref={popoverRef}>
        <span
          className="text-[10px] mr-1 hidden sm:inline"
          style={{ fontFamily: 'var(--font-mono)', color: 'var(--md-on-surface-subtle)' }}
        >
          Ctrl+K
        </span>

        <button
          type="button"
          onClick={() => onSetAaOpen(!aaOpen)}
          data-morphed={aaOpen ? 'true' : 'false'}
          title="Reading comfort, typeface & theme"
          aria-expanded={aaOpen}
          aria-label="Reading comfort and theme settings"
          className="m3-chip inline-flex items-center gap-1 px-2 h-[24px] text-[11px] font-semibold"
          style={{
            background: aaOpen ? 'var(--g-blue-container)' : 'transparent',
            color: aaOpen ? 'var(--g-blue-ink)' : 'var(--md-on-surface-muted)',
            borderColor: aaOpen ? 'var(--g-blue-outline)' : 'transparent',
          }}
        >
          <ThemeIcon size={12} />
          <span>Aa</span>
        </button>

        <button
          type="button"
          onClick={onToggleZen}
          data-morphed={zenMode ? 'true' : 'false'}
          title="Toggle Zen chrome fade (Ctrl+\)"
          className="m3-chip px-2 h-[24px] text-[11px] font-medium"
          style={{
            background: zenMode ? 'var(--g-blue-container)' : 'transparent',
            color: zenMode ? 'var(--g-blue-ink)' : 'var(--md-on-surface-muted)',
            borderColor: zenMode ? 'var(--g-blue-outline)' : 'transparent',
          }}
        >
          Zen
        </button>

        {/* Tucked Aa Reading Comfort & Appearance Popover */}
        {aaOpen && (
          <div
            role="dialog"
            aria-label="Reading comfort"
            className="absolute right-2.5 bottom-[42px] z-40 w-[244px] rounded-[18px] p-3.5 space-y-3"
            style={{
              background: 'var(--md-surface-lowest)',
              border: '1px solid var(--md-outline-variant)',
              boxShadow: 'var(--md-elevation-pop)',
              color: 'var(--md-on-surface)',
            }}
          >
            {/* Theme */}
            <div className="space-y-1.5">
              <div
                className="text-[10.5px] font-semibold uppercase tracking-[0.06em]"
                style={{ color: 'var(--md-on-surface-muted)' }}
              >
                Appearance
              </div>
              <div
                className="grid grid-cols-3 gap-1 p-1 rounded-full"
                style={{ background: 'var(--md-surface-container)' }}
              >
                {(['auto', 'light', 'dark'] as ThemeMode[]).map((mode) => {
                  const active = themeMode === mode;
                  return (
                    <button
                      key={mode}
                      type="button"
                      onClick={() => onSetThemeMode(mode)}
                      className="py-1 rounded-full text-[11px] font-medium capitalize cursor-pointer transition-colors"
                      style={{
                        background: active ? 'var(--md-surface)' : 'transparent',
                        color: active ? 'var(--g-blue-ink)' : 'var(--md-on-surface-muted)',
                        boxShadow: active ? '0 1px 2px rgba(0,0,0,0.08)' : 'none',
                      }}
                    >
                      {mode}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Typeface Pairing */}
            <div className="space-y-1.5">
              <div
                className="text-[10.5px] font-semibold uppercase tracking-[0.06em]"
                style={{ color: 'var(--md-on-surface-muted)' }}
              >
                Typeface
              </div>
              <div className="grid grid-cols-2 gap-1.5">
                {(
                  [
                    { id: 'sans', label: 'Roboto Flex', family: 'var(--font-sans)' },
                    { id: 'serif', label: 'Newsreader', family: 'var(--font-serif)' },
                  ] as Array<{ id: FontPairing; label: string; family: string }>
                ).map((item) => {
                  const active = prefs.font === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => onUpdatePrefs({ font: item.id })}
                      data-morphed={active ? 'true' : 'false'}
                      className="m3-chip py-1.5 px-2 text-[11.5px] font-medium"
                      style={{
                        fontFamily: item.family,
                        background: active ? 'var(--g-blue-container)' : 'var(--md-surface-low)',
                        color: active ? 'var(--g-blue-ink)' : 'var(--md-on-surface-variant)',
                        borderColor: active ? 'var(--g-blue-outline)' : 'var(--md-outline-variant)',
                      }}
                    >
                      {item.label}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Optical Density */}
            <div className="space-y-1.5">
              <div
                className="text-[10.5px] font-semibold uppercase tracking-[0.06em]"
                style={{ color: 'var(--md-on-surface-muted)' }}
              >
                Density
              </div>
              <div className="grid grid-cols-3 gap-1.5">
                {(
                  [
                    { id: 'compact', label: 'Compact' },
                    { id: 'editorial', label: 'Editorial' },
                    { id: 'large', label: 'Large' },
                  ] as Array<{ id: OpticalDensity; label: string }>
                ).map((item) => {
                  const active = prefs.density === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => onUpdatePrefs({ density: item.id })}
                      data-morphed={active ? 'true' : 'false'}
                      className="m3-chip py-1 text-[11px] font-medium"
                      style={{
                        background: active ? 'var(--g-blue-container)' : 'var(--md-surface-low)',
                        color: active ? 'var(--g-blue-ink)' : 'var(--md-on-surface-variant)',
                        borderColor: active ? 'var(--g-blue-outline)' : 'var(--md-outline-variant)',
                      }}
                    >
                      {item.label}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Reduced Motion */}
            <div
              className="pt-2 flex items-center justify-between"
              style={{ borderTop: '1px solid var(--md-outline-variant)' }}
            >
              <span className="text-[11.5px] font-medium" style={{ color: 'var(--md-on-surface-variant)' }}>
                Reduced motion
              </span>
              <button
                type="button"
                role="switch"
                aria-checked={prefs.reducedMotion}
                onClick={() => onUpdatePrefs({ reducedMotion: !prefs.reducedMotion })}
                className="w-9 h-5 rounded-full p-0.5 cursor-pointer transition-colors flex items-center"
                style={{
                  background: prefs.reducedMotion ? 'var(--g-blue-ink)' : 'var(--md-surface-high)',
                  justifyContent: prefs.reducedMotion ? 'flex-end' : 'flex-start',
                }}
              >
                <span
                  className="w-4 h-4 rounded-full block"
                  style={{
                    background: prefs.reducedMotion ? 'var(--g-on-blue)' : 'var(--md-surface)',
                  }}
                />
              </button>
            </div>
          </div>
        )}
      </div>
    </footer>
  );
};
