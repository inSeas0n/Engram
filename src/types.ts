export interface Note {
  id: string;
  title: string;
  body: string;
  live: boolean;
  liveUntil: string | null;
  workspace: string | null;
  pinned: boolean;
  created: string;
  updated: string;
  filePath: string;
  pendingProposals: number;
}

export interface NoteSummary {
  id: string;
  title: string;
  preview: string;
  live: boolean;
  liveUntil: string | null;
  workspace: string | null;
  pinned: boolean;
  created: string;
  updated: string;
  pendingProposals: number;
}

export type ProposalKind = 'insight' | 'task' | 'link' | 'cleanup' | 'title';
export type ProposalStatus = 'pending' | 'accepted' | 'dismissed';

export interface Proposal {
  id: string;
  noteId: string;
  source: string;
  kind: ProposalKind;
  content: string;
  status: ProposalStatus;
  created: string;
}

export interface UpdateNotePatch {
  body?: string;
  live?: boolean;
  liveUntil?: string | null;
  workspace?: string | null;
  pinned?: boolean;
}

export interface VaultInfo {
  vaultDir: string;
  totalCount: number;
  liveCount: number;
  hotkey: string;
}

export type ThemeMode = 'auto' | 'light' | 'dark';
export type FontPairing = 'sans' | 'serif';
export type OpticalDensity = 'compact' | 'editorial' | 'large';

export interface ReadingPrefs {
  font: FontPairing;
  density: OpticalDensity;
  reducedMotion: boolean;
}
