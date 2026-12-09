import type { Note, NoteSummary, Proposal, UpdateNotePatch, VaultInfo } from '../types';
import {
  computeEphemeralLiveUntilIso,
  EPHEMERAL_LIVE_MINUTES,
  isEffectivelyLive,
} from './live';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && Boolean(window.__TAURI_INTERNALS__);
}

async function tauriInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<T>(cmd, args);
}

// Lightweight in-memory fallback so `npm run dev` and headless browser QA work cleanly outside Tauri
const mockNotes: Note[] = [
  {
    id: 'preview-1',
    title: 'Hippo v5.2 Retrieval Architecture',
    body: `# Hippo v5.2 Retrieval Architecture

Keep warm memory under **128 MiB** while streaming \`Sq8Mrl256\` vectors over the fast pipe.

- [x] Verify dual-cone \`neg_query\` invariance
- [ ] Benchmark \`engram_search\` on 500 notes

> Flip **Live** on so Antigravity reads this scratchpad directly over MCP.
`,
    live: true,
    liveUntil: null,
    workspace: 'hippo',
    pinned: false,
    created: new Date(Date.now() - 420_000).toISOString(),
    updated: new Date(Date.now() - 120_000).toISOString(),
    filePath: '~/.antigravity/notes/preview-1.md',
    pendingProposals: 2,
  },
  {
    id: 'preview-2',
    title: 'Cortex v2.0 Shadow Checkpoints',
    body: `# Cortex v2.0 Shadow Checkpoints

Bare external git shadow repo under \`%LOCALAPPDATA%\\cortex\\shadows\`. Never mutate host \`.git/\`.
`,
    live: true,
    liveUntil: null,
    workspace: 'cortex',
    pinned: false,
    created: new Date(Date.now() - 7_200_000).toISOString(),
    updated: new Date(Date.now() - 3_600_000).toISOString(),
    filePath: '~/.antigravity/notes/preview-2.md',
    pendingProposals: 0,
  },
  {
    id: 'preview-3',
    title: 'Private Weekend Hardware Notes',
    body: `# Private Weekend Hardware Notes

Move Fan 1 off controller hub onto motherboard \`SYS_FAN\` header.
`,
    live: false,
    liveUntil: null,
    workspace: null,
    pinned: false,
    created: new Date(Date.now() - 86_400_000).toISOString(),
    updated: new Date(Date.now() - 43_200_000).toISOString(),
    filePath: '~/.antigravity/notes/preview-3.md',
    pendingProposals: 0,
  },
];

const mockProposals: Proposal[] = [
  {
    id: 'prop-1',
    noteId: 'preview-1',
    source: 'Antigravity · hippo-audit',
    kind: 'insight',
    content: 'WAL 2.0 copy-on-swap holds zero read locks on .index.db; concurrent FTS5 searches stay < 2 ms even during active writes.',
    status: 'pending',
    created: new Date(Date.now() - 90_000).toISOString(),
  },
  {
    id: 'prop-2',
    noteId: 'preview-1',
    source: 'Antigravity · cortex',
    kind: 'task',
    content: 'Run agy plugin validate --strict on ~/.gemini/config/plugins/engram after install',
    status: 'pending',
    created: new Date(Date.now() - 45_000).toISOString(),
  },
];

export const api = {
  async getVaultInfo(): Promise<VaultInfo> {
    if (!isTauriRuntime()) {
      return {
        vaultDir: '~/.antigravity/notes',
        totalCount: mockNotes.length,
        liveCount: mockNotes.filter((n) => isEffectivelyLive(n)).length,
        hotkey: 'Alt+Shift+N',
      };
    }
    return tauriInvoke<VaultInfo>('get_vault_info');
  },

  async listNotes(workspace?: string | null, liveOnly = false): Promise<NoteSummary[]> {
    if (!isTauriRuntime()) {
      return mockNotes
        .filter((n) => (!liveOnly || isEffectivelyLive(n)) && (!workspace || n.workspace === workspace))
        .map((n) => ({
          id: n.id,
          title: n.title,
          preview: n.body
            .split('\n')
            .slice(1)
            .join(' ')
            .replace(/[#*`>[\]-]/g, '')
            .replace(/\s+/g, ' ')
            .trim()
            .slice(0, 100),
          live: n.live,
          liveUntil: n.liveUntil,
          workspace: n.workspace,
          pinned: n.pinned,
          created: n.created,
          updated: n.updated,
          pendingProposals: mockProposals.filter((p) => p.noteId === n.id && p.status === 'pending').length,
        }));
    }
    return tauriInvoke<NoteSummary[]>('list_notes', { workspace: workspace ?? null, liveOnly });
  },

  async searchNotes(query: string, workspace?: string | null, liveOnly = false): Promise<NoteSummary[]> {
    if (!isTauriRuntime()) {
      const q = query.trim().toLowerCase();
      const all = await api.listNotes(workspace, liveOnly);
      return q ? all.filter((n) => n.title.toLowerCase().includes(q) || n.preview.toLowerCase().includes(q)) : all;
    }
    return tauriInvoke<NoteSummary[]>('search_notes', { query, workspace: workspace ?? null, liveOnly });
  },

  async getNote(id: string): Promise<Note> {
    if (!isTauriRuntime()) {
      const found = mockNotes.find((n) => n.id === id) ?? mockNotes[0];
      return { ...found };
    }
    return tauriInvoke<Note>('get_note', { id });
  },

  async createNote(workspace?: string | null, live = true, body = ''): Promise<Note> {
    if (!isTauriRuntime()) {
      const now = new Date().toISOString();
      const note: Note = {
        id: `preview-${Date.now()}`,
        title: 'Untitled',
        body,
        live,
        liveUntil: null,
        workspace: workspace ?? null,
        pinned: false,
        created: now,
        updated: now,
        filePath: '~/.antigravity/notes/preview.md',
        pendingProposals: 0,
      };
      mockNotes.unshift(note);
      return note;
    }
    return tauriInvoke<Note>('create_note', { body, workspace: workspace ?? null, live });
  },

  async updateNote(id: string, patch: UpdateNotePatch): Promise<Note> {
    if (!isTauriRuntime()) {
      const target = mockNotes.find((n) => n.id === id);
      if (!target) throw new Error('Note not found');
      if (patch.body !== undefined) target.body = patch.body;
      if (patch.live !== undefined) target.live = patch.live;
      if (patch.liveUntil !== undefined) target.liveUntil = patch.liveUntil;
      if (patch.workspace !== undefined) target.workspace = patch.workspace;
      if (patch.pinned !== undefined) target.pinned = patch.pinned;
      target.updated = new Date().toISOString();
      return { ...target };
    }
    return tauriInvoke<Note>('update_note', { id, patch });
  },

  async setEphemeralLive(id: string, minutes = EPHEMERAL_LIVE_MINUTES): Promise<Note> {
    if (!Number.isSafeInteger(minutes) || minutes < 0) {
      throw new RangeError(
        `setEphemeralLive: minutes must be a non-negative safe integer, got ${minutes}`,
      );
    }
    if (!isTauriRuntime()) {
      return api.updateNote(id, {
        live: false,
        liveUntil: computeEphemeralLiveUntilIso(Date.now(), minutes),
      });
    }
    return tauriInvoke<Note>('set_ephemeral_live', { id, minutes });
  },

  async deleteNote(id: string): Promise<void> {
    if (!isTauriRuntime()) {
      const idx = mockNotes.findIndex((n) => n.id === id);
      if (idx >= 0) mockNotes.splice(idx, 1);
      return;
    }
    return tauriInvoke<void>('delete_note', { id });
  },

  async listProposals(noteId: string): Promise<Proposal[]> {
    if (!isTauriRuntime()) {
      return mockProposals.filter((p) => p.noteId === noteId && p.status === 'pending');
    }
    return tauriInvoke<Proposal[]>('list_proposals', { noteId });
  },

  async acceptProposal(proposalId: string): Promise<Note> {
    if (!isTauriRuntime()) {
      const prop = mockProposals.find((p) => p.id === proposalId);
      if (!prop) throw new Error('Proposal not found');
      prop.status = 'accepted';
      const note = mockNotes.find((n) => n.id === prop.noteId)!;
      const addition = prop.kind === 'task' ? `- [ ] ${prop.content}` : prop.content;
      note.body = `${note.body.trimEnd()}\n\n${addition}\n`;
      return { ...note };
    }
    return tauriInvoke<Note>('accept_proposal', { proposalId });
  },

  async dismissProposal(proposalId: string): Promise<void> {
    if (!isTauriRuntime()) {
      const prop = mockProposals.find((p) => p.id === proposalId);
      if (prop) prop.status = 'dismissed';
      return;
    }
    return tauriInvoke<void>('dismiss_proposal', { proposalId });
  },

  async setAlwaysOnTop(pinned: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return tauriInvoke<void>('set_always_on_top', { pinned });
  },

  async hideToTray(): Promise<void> {
    if (!isTauriRuntime()) return;
    return tauriInvoke<void>('hide_to_tray');
  },

  async startWindowDrag(): Promise<void> {
    if (!isTauriRuntime()) return;
    return tauriInvoke<void>('start_window_drag');
  },

  async listenEvent<T>(eventName: string, handler: (payload: T) => void): Promise<() => void> {
    if (!isTauriRuntime()) return () => {};
    const { listen } = await import('@tauri-apps/api/event');
    const unlisten = await listen<T>(eventName, (event) => handler(event.payload));
    return unlisten;
  },
};
