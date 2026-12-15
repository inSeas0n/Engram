export interface NoteSaveQueueOptions {
  debounceMs?: number;
  writeNote: (id: string, body: string) => Promise<unknown>;
  onAfterWrite?: () => Promise<void> | void;
  onSavingChange?: (saving: boolean) => void;
}

/**
 * Strictly serialized autosave & safe-delete coordinator.
 * Guarantees:
 * - At most one `writeNote` IPC call is in flight at any time.
 * - Deleting a note cancels its debounced save, discards queued edits, and awaits
 *   any in-flight write BEFORE calling `performDelete` so a deleted note can never
 *   fail `flushPendingSave` with `NoteNotFound` or resurrect on disk after unlink.
 */
export class NoteSaveQueue {
  private readonly debounceMs: number;
  private readonly writeNote: (id: string, body: string) => Promise<unknown>;
  private readonly onAfterWrite?: () => Promise<void> | void;
  private readonly onSavingChange?: (saving: boolean) => void;

  private pending: { id: string; body: string } | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private inFlight: Promise<void> | null = null;
  private readonly deletedIds = new Set<string>();

  constructor(options: NoteSaveQueueOptions) {
    this.debounceMs = options.debounceMs ?? 360;
    this.writeNote = options.writeNote;
    this.onAfterWrite = options.onAfterWrite;
    this.onSavingChange = options.onSavingChange;
  }

  isBusy(): boolean {
    return this.pending !== null || this.inFlight !== null;
  }

  isDeleted(id: string): boolean {
    return this.deletedIds.has(id);
  }

  schedule(id: string, body: string): void {
    if (this.deletedIds.has(id)) return;
    this.pending = { id, body };
    this.onSavingChange?.(true);

    if (this.timer !== null) {
      clearTimeout(this.timer);
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.drain();
    }, this.debounceMs);
  }

  async flush(): Promise<void> {
    await this.drain();
  }

  async drain(): Promise<void> {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }

    while (this.inFlight) {
      await this.inFlight;
    }

    if (!this.pending) {
      this.onSavingChange?.(false);
      return;
    }

    const run = (async () => {
      let wroteAny = false;
      while (this.pending) {
        const payload = this.pending;
        this.pending = null;
        if (this.deletedIds.has(payload.id)) {
          continue;
        }
        this.onSavingChange?.(true);
        wroteAny = true;
        await this.writeNote(payload.id, payload.body);
      }
      if (wroteAny && this.onAfterWrite) {
        await this.onAfterWrite();
      }
    })();

    this.inFlight = run;
    let runFailed = false;
    try {
      await run;
    } catch (err) {
      runFailed = true;
      throw err;
    } finally {
      if (this.inFlight === run) {
        this.inFlight = null;
      }
      if (this.pending && this.timer === null) {
        if (runFailed) {
          // Newer edits arrived while the failed write was in flight; schedule one retry
          // instead of leaving them orphaned with `saving = true` forever.
          this.timer = setTimeout(() => {
            this.timer = null;
            void this.drain().catch(() => {});
          }, this.debounceMs);
        }
      } else if (!this.pending && this.timer === null) {
        this.onSavingChange?.(false);
      }
    }

    // If a new edit arrived during `onAfterWrite()` after a clean run, drain it before
    // returning so `flush()` strictly guarantees zero pending or in-flight writes.
    if (!runFailed && (this.pending || this.inFlight)) {
      await this.drain();
    }
  }

  async deleteNote(id: string, performDelete: (noteId: string) => Promise<void>): Promise<void> {
    // 1. Immediately block any future schedule() or queued drain() writes for this ID.
    this.deletedIds.add(id);

    // 2. Cancel debounced timer and discard any unsaved draft for the note being deleted.
    if (this.pending?.id === id) {
      if (this.timer !== null) {
        clearTimeout(this.timer);
        this.timer = null;
      }
      this.pending = null;
    }

    // 3. Wait for any in-flight save to finish BEFORE unlinking on disk so an in-flight
    //    write can never finish afterward and resurrect the deleted note.
    if (this.inFlight) {
      try {
        await this.inFlight;
      } catch {
        // Proceed with deletion even if a prior write failed.
      }
    }

    // Re-check in case an edit raced while awaiting inFlight.
    if (this.pending?.id === id) {
      if (this.timer !== null) {
        clearTimeout(this.timer);
        this.timer = null;
      }
      this.pending = null;
    }

    if (!this.pending && !this.inFlight && this.timer === null) {
      this.onSavingChange?.(false);
    }

    await performDelete(id);
  }

  dispose(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
  }
}
