import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, isTauriRuntime } from './lib/api';
import {
  EPHEMERAL_LIVE_MINUTES,
  getLiveUntilRemainingMs,
  isEffectivelyLive,
  isEphemeralLive,
} from './lib/live';
import { deriveTitleFromMarkdown } from './lib/markdown';
import { NoteSaveQueue } from './lib/saveQueue';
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
  const [nowMs, setNowMs] = useState(() => Date.now());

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

  const openSeqRef = useRef(0);

  const searchQueryRef = useRef(searchQuery);
  searchQueryRef.current = searchQuery;

  const liveOnlyFilterRef = useRef(liveOnlyFilter);
  liveOnlyFilterRef.current = liveOnlyFilter;

  const saveQueueRef = useRef<NoteSaveQueue | null>(null);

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

  // Tick countdown clock only while any ephemeral live_until timer is active
  const hasAnyActiveEphemeral = useMemo(() => {
    if (isEphemeralLive(activeNote, nowMs)) return true;
    return notes.some((n) => isEphemeralLive(n, nowMs));
  }, [activeNote, notes, nowMs]);

  const prevActiveEphemeralRef = useRef(false);
  useEffect(() => {
    const activeNow = isEphemeralLive(activeNote, nowMs);
    if (prevActiveEphemeralRef.current && !activeNow) {
      void refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
    }
    prevActiveEphemeralRef.current = activeNow;
  }, [activeNote, nowMs, refreshNoteList]);

  useEffect(() => {
    if (!hasAnyActiveEphemeral) return;
    const handle = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(handle);
  }, [hasAnyActiveEphemeral]);

  // Strictly serialized save & safe-delete queue: eliminates concurrent out-of-order writes,
  // in-flight flush races, and delete-while-saving NoteNotFound / zombie resurrection races.
  const getSaveQueue = useCallback(() => {
    if (!saveQueueRef.current) {
      saveQueueRef.current = new NoteSaveQueue({
        debounceMs: 360,
        writeNote: (id, body) => api.updateNote(id, { body }),
        onAfterWrite: async () => {
          await refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
        },
        onSavingChange: setSaving,
      });
    }
    return saveQueueRef.current;
  }, [refreshNoteList]);

  useEffect(() => {
    return () => {
      saveQueueRef.current?.dispose();
    };
  }, []);

  const flushPendingSave = useCallback(async () => {
    await getSaveQueue().flush();
  }, [getSaveQueue]);

  const openNote = useCallback(
    async (id: string, bumpFocus = true) => {
      const seq = ++openSeqRef.current;
      await flushPendingSave();
      if (seq !== openSeqRef.current) return;
      const note = await api.getNote(id);
      if (seq !== openSeqRef.current) return;
      setActiveNote(note);
      setDisplayTitle(note.title);
      setEditorRevision((r) => r + 1);
      await refreshProposals(note.id);
      if (seq !== openSeqRef.current) return;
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
        const targetId =
          initialState === 'local'
            ? (list.find((n) => !isEffectivelyLive(n))?.id ?? list[0].id)
            : list[0].id;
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
    await refreshNoteList('', liveOnlyFilterRef.current);
    setFocusNonce((n) => n + 1);
  }, [activeNote?.workspace, flushPendingSave, refreshNoteList]);

  const openNoteRef = useRef(openNote);
  openNoteRef.current = openNote;

  const handleCreateNewRef = useRef(handleCreateNew);
  handleCreateNewRef.current = handleCreateNew;

  const refreshNoteListRef = useRef(refreshNoteList);
  refreshNoteListRef.current = refreshNoteList;

  const refreshProposalsRef = useRef(refreshProposals);
  refreshProposalsRef.current = refreshProposals;

  const proposalBusyRef = useRef(false);

  // Subscribe ONCE to native Tauri events with cancelled guard + ref-stabilized handlers
  // so typing in Ctrl+K or StrictMode double-mounts never tear down or leak async listeners.
  useEffect(() => {
    let cancelled = false;
    const cleanups: Array<() => void> = [];

    const register = <T,>(eventName: string, handler: (payload: T) => void) => {
      void api.listenEvent<T>(eventName, handler).then((unlisten) => {
        if (cancelled) {
          unlisten();
        } else {
          cleanups.push(unlisten);
        }
      });
    };

    register<void>('vault://proposals-changed', async () => {
      const cur = activeNoteIdRef.current;
      if (cur) {
        await refreshProposalsRef.current(cur);
      }
      await refreshNoteListRef.current(searchQueryRef.current, liveOnlyFilterRef.current);
    });

    register<string[]>('vault://changed', async (changedIds) => {
      const remaining = await refreshNoteListRef.current(
        searchQueryRef.current,
        liveOnlyFilterRef.current,
      );
      const cur = activeNoteIdRef.current;
      const queue = saveQueueRef.current;
      if (cur && changedIds.includes(cur) && !queue?.isBusy()) {
        try {
          const fresh = await api.getNote(cur);
          if (activeNoteIdRef.current === cur && !queue?.isBusy()) {
            setActiveNote(fresh);
            setDisplayTitle(fresh.title);
            setEditorRevision((r) => r + 1);
          }
        } catch {
          // External deletion or invalidation: fall back cleanly to next available note or empty state.
          if (activeNoteIdRef.current !== cur || queue?.isBusy()) return;
          try {
            const candidates = remaining.some((n) => n.id !== cur)
              ? remaining
              : await api.listNotes(null, false);
            const next = candidates.find((n) => n.id !== cur);
            if (next) {
              await openNoteRef.current(next.id, false);
              return;
            }
          } catch {
            // Fall through to clean empty state if fallback load also fails.
          }
          if (activeNoteIdRef.current === cur) {
            setActiveNote(null);
            setDisplayTitle('Untitled');
            setProposals([]);
            setEditorRevision((r) => r + 1);
          }
        }
      }
    });

    register<void>('app://new-note', () => {
      void handleCreateNewRef.current();
    });

    register<void>('app://focused', () => {
      setFocusNonce((n) => n + 1);
    });

    return () => {
      cancelled = true;
      cleanups.forEach((fn) => fn());
    };
  }, []);

  const handleMarkdownChange = useCallback(
    (nextBody: string) => {
      const id = activeNoteIdRef.current;
      const queue = getSaveQueue();
      if (!id || queue.isDeleted(id)) return;

      const derived = deriveTitleFromMarkdown(nextBody);
      setDisplayTitle(derived);
      setActiveNote((prev) =>
        prev && prev.id === id ? { ...prev, body: nextBody, title: derived } : prev,
      );
      queue.schedule(id, nextBody);
    },
    [getSaveQueue],
  );

  const handleToggleLive = useCallback(
    async (ephemeral = false) => {
      if (!activeNote) return;
      await flushPendingSave();
      const now = Date.now();
      let updated: Note;
      if (ephemeral) {
        updated = await api.setEphemeralLive(activeNote.id, EPHEMERAL_LIVE_MINUTES);
      } else {
        const currentlyLive =
          activeNote.live || getLiveUntilRemainingMs(activeNote.liveUntil, now) > 0;
        updated = await api.updateNote(activeNote.id, {
          live: !currentlyLive,
          liveUntil: null,
        });
      }
      setNowMs(Date.now());
      if (activeNoteIdRef.current === updated.id) {
        setActiveNote(updated);
      }
      await refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
    },
    [activeNote, flushPendingSave, refreshNoteList],
  );

  const handleSaveWorkspace = useCallback(
    async (workspace: string | null) => {
      if (!activeNote) return;
      await flushPendingSave();
      const updated = await api.updateNote(activeNote.id, { workspace });
      if (activeNoteIdRef.current === updated.id) {
        setActiveNote(updated);
      }
      await refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
    },
    [activeNote, flushPendingSave, refreshNoteList],
  );

  const handleTogglePin = useCallback(async () => {
    const next = !pinnedOnTop;
    setPinnedOnTop(next);
    await api.setAlwaysOnTop(next);
  }, [pinnedOnTop]);

  const handleDeleteNote = useCallback(
    async (id: string) => {
      await getSaveQueue().deleteNote(id, (noteId) => api.deleteNote(noteId));
      const remaining = await refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
      if (activeNoteIdRef.current === id) {
        if (remaining.length > 0) {
          await openNote(remaining[0].id, true);
        } else {
          await handleCreateNew();
        }
      }
    },
    [getSaveQueue, handleCreateNew, openNote, refreshNoteList],
  );

  const handleAcceptProposal = useCallback(
    async (proposalId: string) => {
      if (proposalBusyRef.current) return;
      proposalBusyRef.current = true;
      setBusyProposalId(proposalId);
      try {
        await flushPendingSave();
        const updated = await api.acceptProposal(proposalId);
        if (activeNoteIdRef.current === updated.id) {
          setActiveNote(updated);
          setDisplayTitle(updated.title);
          setEditorRevision((r) => r + 1);
          await refreshProposals(updated.id);
        }
        await refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
      } finally {
        proposalBusyRef.current = false;
        setBusyProposalId(null);
      }
    },
    [flushPendingSave, refreshNoteList, refreshProposals],
  );

  const handleDismissProposal = useCallback(
    async (proposalId: string) => {
      if (proposalBusyRef.current) return;
      proposalBusyRef.current = true;
      setBusyProposalId(proposalId);
      try {
        await api.dismissProposal(proposalId);
        const cur = activeNoteIdRef.current;
        if (cur) {
          await refreshProposals(cur);
        }
        await refreshNoteList(searchQueryRef.current, liveOnlyFilterRef.current);
      } finally {
        proposalBusyRef.current = false;
        setBusyProposalId(null);
      }
    },
    [refreshNoteList, refreshProposals],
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
        void handleToggleLive(e.altKey);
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

  const isLive = isEffectivelyLive(activeNote, nowMs);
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
        live={activeNote?.live ?? false}
        liveUntil={activeNote?.liveUntil ?? null}
        nowMs={nowMs}
        pinnedOnTop={pinnedOnTop}
        pendingProposals={proposals.length}
        switcherOpen={switcherOpen}
        onToggleSwitcher={() => {
          setAaOpen(false);
          setSwitcherOpen((o) => !o);
        }}
        onToggleLive={(ephemeral) => void handleToggleLive(ephemeral)}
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
        nowMs={nowMs}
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
