import test from 'node:test';
import assert from 'node:assert/strict';
import { NoteSaveQueue } from '../src/lib/saveQueue.ts';

test('delete within debounce window cancels pending save and avoids NoteNotFound on flush', async () => {
  const existing = new Set(['n1', 'n2']);
  const writes = [];
  const savingEvents = [];

  const queue = new NoteSaveQueue({
    debounceMs: 80,
    writeNote: async (id, body) => {
      if (!existing.has(id)) {
        throw new Error(`NoteNotFound: ${id}`);
      }
      writes.push({ id, body });
    },
    onSavingChange: (s) => savingEvents.push(s),
  });

  // User types in n1, then deletes n1 before the 80ms debounce fires.
  queue.schedule('n1', '# Draft that must be discarded');
  assert.equal(queue.isBusy(), true);

  await queue.deleteNote('n1', async (id) => {
    existing.delete(id);
  });

  // Subsequent openNote('n2') calls flush(); must NOT attempt updateNote('n1')!
  await queue.flush();
  await new Promise((r) => setTimeout(r, 120));

  assert.equal(writes.length, 0, 'deleted note draft must never be written');
  assert.equal(existing.has('n1'), false);
  assert.equal(queue.isBusy(), false);
  assert.equal(savingEvents.at(-1), false);
});

test('delete during in-flight autosave waits for write completion before unlinking (no zombie resurrection)', async () => {
  const events = [];
  const disk = new Map([['n1', '# Initial']]);

  let releaseInFlightWrite;
  const writeStarted = new Promise((resolve) => {
    releaseInFlightWrite = resolve;
  });
  let finishWrite;
  const writeGate = new Promise((resolve) => {
    finishWrite = resolve;
  });

  const queue = new NoteSaveQueue({
    debounceMs: 10,
    writeNote: async (id, body) => {
      events.push(`write:start:${id}:${body}`);
      releaseInFlightWrite();
      await writeGate;
      disk.set(id, body);
      events.push(`write:end:${id}:${body}`);
    },
  });

  queue.schedule('n1', 'v1');
  const drainPromise = queue.drain();
  await writeStarted;

  // User also queues a newer draft v2 AND clicks Delete while v1 write is still in flight!
  queue.schedule('n1', 'v2-must-not-write');
  const deletePromise = queue.deleteNote('n1', async (id) => {
    events.push(`delete:${id}`);
    disk.delete(id);
  });

  // Give microtasks a tick: delete must STILL be waiting for in-flight write v1!
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(events, ['write:start:n1:v1'], 'delete must wait until in-flight save completes');

  // Now finish the in-flight write
  finishWrite();
  await Promise.all([drainPromise, deletePromise]);

  assert.deepEqual(events, [
    'write:start:n1:v1',
    'write:end:n1:v1',
    'delete:n1',
  ]);
  assert.equal(disk.has('n1'), false, 'deleted note must stay deleted with zero zombie resurrection');
});

test('deleting non-active note preserves active note pending edits', async () => {
  const writes = [];
  const deleted = [];

  const queue = new NoteSaveQueue({
    debounceMs: 50,
    writeNote: async (id, body) => {
      writes.push({ id, body });
    },
  });

  queue.schedule('active-a', 'keep me');
  await queue.deleteNote('other-b', async (id) => {
    deleted.push(id);
  });
  await queue.flush();

  assert.deepEqual(deleted, ['other-b']);
  assert.deepEqual(writes, [{ id: 'active-a', body: 'keep me' }]);
});
