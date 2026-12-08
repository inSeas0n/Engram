import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, isTauriRuntime } from './lib/api';
import { deriveTitleFromMarkdown } from './lib/markdown';
import type { Note, NoteSummary, Proposal, ReadingPrefs, ThemeMode } from './types';
import { WhisperHeader } from './components/WhisperHeader';
import { MarkdownEditor } from './components/MarkdownEditor';
import { WhisperProposals } from './components/WhisperProposals';
import { NoteSwitcher } from './components/NoteSwitcher';
import { MicroFooter } from './components/MicroFooter';

const THEME_KEY = 'engram.theme';
const PREFS_KEY = 'engram.prefs';

function readPreviewParams(): URLSearchParams | null {
  if (isTauriRuntime() || typeof window === 'undefined') return null;
  const params = new URLSearchParams(window.location.search);
  return params.size > 0 ? params : null;
}

function loadReadingPrefs(): ReadingPrefs {
  const preview = readPreviewParams();
  const base: ReadingPrefs = { font: 'sans', density: 'editorial', reducedMotion: false };
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<ReadingPrefs>;
      if (parsed.font === 'sans' || parsed.font === 'serif') base.font = parsed.font;
      if (parsed.density === 'compact' || parsed.density === 'editorial' || parsed.density === 'large') {
        base.density = parsed.density;
      }
      if (typeof parsed.reducedMotion === 'boolean') base.reducedMotion = parsed.reducedMotion;
    }
  } catch {
    // Ignore malformed localStorage entries
  }
  if (preview) {
    const f = preview.get('font');
    if (f === 'sans' || f === 'serif') base.font = f;
    const d = preview.get('density');
    if (d === 'compact' || d === 'editorial' || d === 'large') base.density = d;
  }
  return base;
}

export default function App() {
  const preview = useMemo(() => readPreviewParams(), []);
  const initialState = preview?.get('state') ?? null;

  const [notes, setNotes] = useState<NoteSummary[]>([]);
  const [activeNote, setActiveNote] = useState<Note | null>(null);
  const [displayTitle, setDisplayTitle] = useState<string>('Untitled');
  const [editorRevision, setEditorRevision] = useState(0);
  const [focusNonce, setFocusNonce] = useState(0);

  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [busyProposalId, setBusyProposalId] = useState<string | null>(null);

  const [switcherOpen, setSwitcherOpen] = useState(initialState === 'switcher');
  const [aaOpen, setAaOpen] = useState(initialState === 'aa');
  const [searchQuery, setSearchQuery] = useState('');
  const [liveOnlyFilter, setLiveOnlyFilter] = useState(false);

  const [pinnedOnTop, setPinnedOnTop] = useState(false);
  const [zenMode, setZenMode] = useState(initialState === 'zen');
  const [windowFocused, setWindowFocused] = useState(true);
  const [saving, setSaving] = useState(false);

  const [themeMode, setThemeMode] = useState<ThemeMode>(() => {
    const previewTheme = preview?.get('theme');
    if (previewTheme === 'light' || previewTheme === 'dark' || previewTheme === 'auto') {
      return previewTheme;
    }
    const saved = localStorage.getItem(THEME_KEY);
    return saved === 'dark' || saved === 'light' || saved === 'auto' ? saved : 'auto';
  });

  const [prefs, setPrefs] = useState<ReadingPrefs>(loadReadingPrefs);

  const activeNoteIdRef = useRef<string | null>(null);
  activeNoteIdRef.current = activeNote?.id ?? null;

  const saveTimerRef = useRef<number | null>(null);
  const pendingBodyRef = useRef<{ id: string; body: string } | null>(null);

  // Sync Material 3 Light / Dark theme with OS or explicit choice
  useEffect(() => {
    if (!preview?.get('theme')) {
      localStorage.setItem(THEME_KEY, themeMode);
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const resolved = themeMode === 'auto' ? (mq.matches ? 'dark' : 'light') : themeMode;
      document.documentElement.setAttribute('data-theme', resolved);
    };
    apply();
    mq.addEventListener('change', apply);
    return () => mq.removeEventListener('change', apply);
  }, [themeMode, preview]);

  // Persist reading comfort prefs
  useEffect(() => {
    if (!preview) {
      localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
    }
  }, [prefs, preview]);

  // Track window focus for calm ambient chrome fade
  useEffect(() => {
    const onFocus = () => setWindowFocused(true);
    const onBlur = () => setWindowFocused(false);
    window.addEventListener('focus', onFocus);
    window.addEventListener('blur', onBlur);
    return () => {
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('blur', onBlur);
    };
  }, []);

  const refreshNoteList = useCallback(async (query = '', liveOnly = false) => {
    const list = query.trim()
      ? await api.searchNotes(query, null, liveOnly)
      : await api.listNotes(null, liveOnly);
    setNotes(list);
    return list;
  }, []);

  const refreshProposals = useCallback(async (noteId: string) => {
    const list = await api.listProposals(noteId);
    setProposals(list);
  }, []);

  const flushPendingSave = useCallback(async () => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    const pending = pendingBodyRef.current;
    if (!pending) return;
    pendingBodyRef.current = null;
    setSaving(true);
    try {
      await api.updateNote(pending.id, { body: pending.body });
    } finally {
      setSaving(false);
    }
  }, []);

  const openNote = useCallback(
    async (id: string, bumpFocus = true) => {
      await flushPendingSave();
      const note = await api.getNote(id);
      setActiveNote(note);
      setDisplayTitle(note.title);
      setEditorRevision((r) => r + 1);
      await refreshProposals(note.id);
      if (bumpFocus) setFocusNonce((n) => n + 1);
    },
    [flushPendingSave, refreshProposals],
  );

  // Initial vault load
  useEffect(() => {
    let mounted = true;
    (async () => {
      const list = await refreshNoteList('', false);
      if (!mounted) return;
      if (list.length > 0) {
        const targetId = initialState === 'local' ? (list.find((n) => !n.live)?.id ?? list[0].id) : list[0].id;
        await openNote(targetId, !initialState);
      } else {
        const created = await api.createNote(null, true, '');
        if (!mounted) return;
        setActiveNote(created);
        setDisplayTitle(created.title);
        setEditorRevision((r) => r + 1);
        await refreshNoteList('', false);
        setFocusNonce((n) => n + 1);
      }
    })();
    return () => {
      mounted = false;
    };
  }, [initialState, openNote, refreshNoteList]);

  // Live search updates when switcher is open
  useEffect(() => {
    if (!switcherOpen) return;
    const handle = window.setTimeout(() => {
      void refreshNoteList(searchQuery, liveOnlyFilter);
    }, 60);
    return () => window.clearTimeout(handle);
  }, [switcherOpen, searchQuery, liveOnlyFilter, refreshNoteList]);

  const handleCreateNew = useCallback(async () => {
    await flushPendingSave();
    const inheritedWs = activeNote?.workspace ?? null;
    const fresh = await api.createNote(inheritedWs, true, '');
    setActiveNote(fresh);
    setDisplayTitle('Untitled');
    setProposals([]);
    setEditorRevision((r) => r + 1);
    setSwitcherOpen(false);
    setAaOpen(false);
    setSearchQuery('');
    await refreshNoteList('', liveOnlyFilter);
    setFocusNonce((n) => n + 1);
  }, [activeNote?.workspace, flushPendingSave, liveOnlyFilter, refreshNoteList]);

  // Subscribe to native Tauri events (live MCP proposals, external .md edits, tray/hotkey triggers)
  useEffect(() => {
    const cleanups: Array<() => void> = [];

    void api
      .listenEvent<void>('vault://proposals-changed', async () => {
        const cur = activeNoteIdRef.current;
        if (cur) {
          await refreshProposals(cur);
        }
        await refreshNoteList(searchQuery, liveOnlyFilter);
      })
      .then((fn) => cleanups.push(fn));

    void api
      .listenEvent<string[]>('vault://changed', async (changedIds) => {
        await refreshNoteList(searchQuery, liveOnlyFilter);
        const cur = activeNoteIdRef.current;
        if (cur && changedIds.includes(cur) && !pendingBodyRef.current) {
          const fresh = await api.getNote(cur);
          setActiveNote(fresh);
          setDisplayTitle(fresh.title);
          setEditorRevision((r) => r + 1);
        }
      })
      .then((fn) => cleanups.push(fn));

    void api
      .listenEvent<void>('app://new-note', () => {
        void handleCreateNew();
      })
      .then((fn) => cleanups.push(fn));

    void api
      .listenEvent<void>('app://focused', () => {
        setFocusNonce((n) => n + 1);
      })
      .then((fn) => cleanups.push(fn));

    return () => {
      cleanups.forEach((fn) => fn());
    };
  }, [handleCreateNew, liveOnlyFilter, refreshNoteList, refreshProposals, searchQuery]);

  const handleMarkdownChange = useCallback(
    (nextBody: string) => {
      const id = activeNoteIdRef.current;
      if (!id) return;

      const derived = deriveTitleFromMarkdown(nextBody);
      setDisplayTitle(derived);
      setActiveNote((prev) => (prev && prev.id === id ? { ...prev, body: nextBody, title: derived } : prev));
      pendingBodyRef.current = { id, body: nextBody };
      setSaving(true);

      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
      }
      saveTimerRef.current = window.setTimeout(async () => {
        saveTimerRef.current = null;
        const payload = pendingBodyRef.current;
        if (!payload) return;
        pendingBodyRef.current = null;
        try {
          await api.updateNote(payload.id, { body: payload.body });
          await refreshNoteList(searchQuery, liveOnlyFilter);
        } finally {
          setSaving(false);
        }
      }, 360);
    },
    [liveOnlyFilter, refreshNoteList, searchQuery],
  );

  const handleToggleLive = useCallback(async () => {
    if (!activeNote) return;
    await flushPendingSave();
    const updated = await api.updateNote(activeNote.id, { live: !activeNote.live });
    setActiveNote(updated);
    await refreshNoteList(searchQuery, liveOnlyFilter);
  }, [activeNote, flushPendingSave, liveOnlyFilter, refreshNoteList, searchQuery]);

  const handleSaveWorkspace = useCallback(
    async (workspace: string | null) => {
      if (!activeNote) return;
      await flushPendingSave();
      const updated = await api.updateNote(activeNote.id, { workspace });
      setActiveNote(updated);
      await refreshNoteList(searchQuery, liveOnlyFilter);
    },
    [activeNote, flushPendingSave, liveOnlyFilter, refreshNoteList, searchQuery],
  );

  const handleTogglePin = useCallback(async () => {
    const next = !pinnedOnTop;
    setPinnedOnTop(next);
    await api.setAlwaysOnTop(next);
  }, [pinnedOnTop]);

  const handleDeleteNote = useCallback(
    async (id: string) => {
      await api.deleteNote(id);
      const remaining = await refreshNoteList(searchQuery, liveOnlyFilter);
      if (activeNote?.id === id) {
        if (remaining.length > 0) {
          await openNote(remaining[0].id, true);
        } else {
          await handleCreateNew();
        }
      }
    },
    [activeNote?.id, handleCreateNew, liveOnlyFilter, openNote, refreshNoteList, searchQuery],
  );

  const handleAcceptProposal = useCallback(
    async (proposalId: string) => {
      setBusyProposalId(proposalId);
      try {
        await flushPendingSave();
        const updated = await api.acceptProposal(proposalId);
        setActiveNote(updated);
        setDisplayTitle(updated.title);
        setEditorRevision((r) => r + 1);
        await refreshProposals(updated.id);
        await refreshNoteList(searchQuery, liveOnlyFilter);
      } finally {
        setBusyProposalId(null);
      }
    },
    [flushPendingSave, liveOnlyFilter, refreshNoteList, refreshProposals, searchQuery],
  );

  const handleDismissProposal = useCallback(
    async (proposalId: string) => {
      setBusyProposalId(proposalId);
      try {
        await api.dismissProposal(proposalId);
        if (activeNote) {
          await refreshProposals(activeNote.id);
        }
        await refreshNoteList(searchQuery, liveOnlyFilter);
      } finally {
        setBusyProposalId(null);
      }
    },
    [activeNote, liveOnlyFilter, refreshNoteList, refreshProposals, searchQuery],
  );

  // Global in-window keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setAaOpen(false);
        setSwitcherOpen((open) => !open);
        return;
      }
      if (mod && !e.shiftKey && e.key.toLowerCase() === 'n') {
        e.preventDefault();
        void handleCreateNew();
        return;
      }
      if (mod && e.shiftKey && e.key.toLowerCase() === 'l') {
        e.preventDefault();
        void handleToggleLive();
        return;
      }
      if (mod && e.shiftKey && e.key.toLowerCase() === 'p') {
        e.preventDefault();
        void handleTogglePin();
        return;
      }
      if (mod && e.key === '\\') {
        e.preventDefault();
        setZenMode((z) => !z);
        return;
      }
      if (e.key === 'Escape' && switcherOpen) {
        e.preventDefault();
        setSwitcherOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [handleCreateNew, handleToggleLive, handleTogglePin, switcherOpen]);

  const isLive = activeNote?.live ?? false;
  const dimChrome = (zenMode || !windowFocused) && !switcherOpen && !aaOpen;

  return (
    <div
      className="app-shell"
      data-live={isLive ? 'true' : 'false'}
      data-zen={zenMode ? 'true' : 'false'}
      data-dim-chrome={dimChrome ? 'true' : 'false'}
      data-font={prefs.font}
      data-density={prefs.density}
      data-reduced-motion={prefs.reducedMotion ? 'true' : 'false'}
    >
      {/* Subtle 2.5px Google 4-color live indicator hairline */}
      <div className="rainbow-crown" aria-hidden="true" />

      <WhisperHeader
        title={displayTitle}
        live={isLive}
        pinnedOnTop={pinnedOnTop}
        pendingProposals={proposals.length}
        switcherOpen={switcherOpen}
        onToggleSwitcher={() => {
          setAaOpen(false);
          setSwitcherOpen((o) => !o);
        }}
        onToggleLive={() => void handleToggleLive()}
        onTogglePin={() => void handleTogglePin()}
        onNewNote={() => void handleCreateNew()}
        onHide={() => void api.hideToTray()}
      />

      {/* Writing Canvas + Quiet Margin Whispers */}
      <main className="flex-1 overflow-y-auto slim-scroll px-5 py-4 flex flex-col">
        {activeNote && (
          <MarkdownEditor
            noteId={activeNote.id}
            revision={editorRevision}
            initialMarkdown={activeNote.body}
            focusNonce={focusNonce}
            onChangeMarkdown={handleMarkdownChange}
          />
        )}

        <WhisperProposals
          proposals={proposals}
          busyId={busyProposalId}
          onAccept={(id) => void handleAcceptProposal(id)}
          onDismiss={(id) => void handleDismissProposal(id)}
        />
      </main>

      <MicroFooter
        workspace={activeNote?.workspace ?? null}
        saving={saving}
        zenMode={zenMode}
        themeMode={themeMode}
        prefs={prefs}
        aaOpen={aaOpen}
        onSetAaOpen={(open) => {
          if (open) setSwitcherOpen(false);
          setAaOpen(open);
        }}
        onSaveWorkspace={(ws) => void handleSaveWorkspace(ws)}
        onSetThemeMode={setThemeMode}
        onUpdatePrefs={(patch) => setPrefs((prev) => ({ ...prev, ...patch }))}
        onToggleZen={() => setZenMode((z) => !z)}
      />

      <NoteSwitcher
        open={switcherOpen}
        activeId={activeNote?.id ?? null}
        activeWorkspace={activeNote?.workspace ?? null}
        notes={notes}
        query={searchQuery}
        liveOnly={liveOnlyFilter}
        onQueryChange={setSearchQuery}
        onToggleLiveOnly={() => setLiveOnlyFilter((v) => !v)}
        onSelect={(id) => {
          setSwitcherOpen(false);
          void openNote(id, true);
        }}
        onCreateNew={() => void handleCreateNew()}
        onDelete={(id) => void handleDeleteNote(id)}
        onClose={() => setSwitcherOpen(false)}
      />
    </div>
  );
}
