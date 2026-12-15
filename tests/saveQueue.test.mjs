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

test('concurrent flush() waits for chained second write started after onAfterWrite', async () => {
  const events = [];
  let releaseAfterWrite;
  const afterWriteGate = new Promise((resolve) => {
    releaseAfterWrite = resolve;
  });
  let afterWriteEntered;
  const afterWriteReady = new Promise((resolve) => {
    afterWriteEntered = resolve;
  });
  let releaseV2;
  const v2Gate = new Promise((resolve) => {
    releaseV2 = resolve;
  });
  let v2Started;
  const v2Ready = new Promise((resolve) => {
    v2Started = resolve;
  });
  let afterWriteCount = 0;

  const queue = new NoteSaveQueue({
    debounceMs: 50,
    writeNote: async (id, body) => {
      events.push(`write:start:${body}`);
      if (body === 'v2') {
        v2Started();
        await v2Gate;
      }
      events.push(`write:end:${body}`);
    },
    onAfterWrite: async () => {
      afterWriteCount += 1;
      if (afterWriteCount === 1) {
        afterWriteEntered();
        await afterWriteGate;
      }
    },
  });

  queue.schedule('n1', 'v1');
  const firstDrain = queue.drain();
  await afterWriteReady;

  // Queue v2 while run1 is in onAfterWrite, then call drain() + flush() concurrently.
  queue.schedule('n1', 'v2');
  const secondDrain = queue.drain();
  let flushResolved = false;
  const flushPromise = queue.flush().then(() => {
    flushResolved = true;
  });

  releaseAfterWrite();
  await v2Ready;
  await new Promise((r) => setTimeout(r, 15));
  assert.equal(
    flushResolved,
    false,
    'flush() must not resolve while chained v2 write is still in flight',
  );

  releaseV2();
  await Promise.all([firstDrain, secondDrain, flushPromise]);
  assert.equal(flushResolved, true);
  assert.equal(queue.isBusy(), false);
  assert.deepEqual(events, [
    'write:start:v1',
    'write:end:v1',
    'write:start:v2',
    'write:end:v2',
  ]);
});

test('newer pending edit queued during a failed write is not orphaned', async () => {
  const writes = [];
  const savingEvents = [];
  let releaseV1;
  const v1Gate = new Promise((resolve) => {
    releaseV1 = resolve;
  });
  let v1Started;
  const v1Ready = new Promise((resolve) => {
    v1Started = resolve;
  });

  const queue = new NoteSaveQueue({
    debounceMs: 15,
    writeNote: async (id, body) => {
      if (body === 'v1-fail') {
        v1Started();
        await v1Gate;
        throw new Error('transient disk error');
      }
      writes.push({ id, body });
    },
    onSavingChange: (s) => savingEvents.push(s),
  });

  queue.schedule('n1', 'v1-fail');
  const failedDrain = queue.drain();
  await v1Ready;

  // User types v2 while v1 is in flight and about to fail.
  queue.schedule('n1', 'v2-ok');
  // Cancel timer as a concurrent drain/flush would, leaving pending without a timer.
  releaseV1();
  await assert.rejects(failedDrain, /transient disk error/);

  // Debounced retry must drain v2-ok and clear saving -> false.
  await new Promise((r) => setTimeout(r, 60));
  assert.deepEqual(writes, [{ id: 'n1', body: 'v2-ok' }]);
  assert.equal(queue.isBusy(), false);
  assert.equal(savingEvents.at(-1), false);
});

test('scheduling edits across two notes preserves both drafts without clobbering', async () => {
  const writes = [];
  const queue = new NoteSaveQueue({
    debounceMs: 60,
    writeNote: async (id, body) => {
      writes.push({ id, body });
    },
  });

  queue.schedule('n1', 'draft-a-v1');
  queue.schedule('n1', 'draft-a-v2');
  queue.schedule('n2', 'draft-b-v1');
  await queue.flush();

  assert.deepEqual(writes, [
    { id: 'n1', body: 'draft-a-v2' },
    { id: 'n2', body: 'draft-b-v1' },
  ]);
  assert.equal(queue.isBusy(), false);
});

test('debounced write failure does not trigger unhandledRejection and clears saving state', async () => {
  const unhandled = [];
  const onUnhandled = (reason) => unhandled.push(reason);
  process.on('unhandledRejection', onUnhandled);
  const savingEvents = [];
  try {
    const queue = new NoteSaveQueue({
      debounceMs: 10,
      writeNote: async () => {
        throw new Error('simulated transient lock');
      },
      onSavingChange: (s) => savingEvents.push(s),
    });

    queue.schedule('n1', 'body');
    await new Promise((r) => setTimeout(r, 50));
    assert.equal(unhandled.length, 0, 'debounced drain rejection must be caught');
    assert.equal(queue.isBusy(), false);
    assert.equal(savingEvents.at(-1), false);
  } finally {
    process.off('unhandledRejection', onUnhandled);
  }
});

test('deleteNote waits across chained in-flight writes and preserves sibling pending drafts', async () => {
  const events = [];
  let releaseAfterWrite;
  const afterWriteGate = new Promise((resolve) => {
    releaseAfterWrite = resolve;
  });
  let afterWriteEntered;
  const afterWriteReady = new Promise((resolve) => {
    afterWriteEntered = resolve;
  });
  let releaseSecond;
  const secondGate = new Promise((resolve) => {
    releaseSecond = resolve;
  });
  let secondStarted;
  const secondReady = new Promise((resolve) => {
    secondStarted = resolve;
  });
  let afterCount = 0;

  const queue = new NoteSaveQueue({
    debounceMs: 50,
    writeNote: async (id, body) => {
      events.push(`write:start:${id}:${body}`);
      if (id === 'n2' && body === 'second') {
        secondStarted();
        await secondGate;
      }
      events.push(`write:end:${id}:${body}`);
    },
    onAfterWrite: async () => {
      afterCount += 1;
      if (afterCount === 1) {
        afterWriteEntered();
        await afterWriteGate;
      }
    },
  });

  queue.schedule('n1', 'first');
  const d1 = queue.drain();
  await afterWriteReady;

  queue.schedule('n2', 'second');
  const d2 = queue.drain();
  let deletedDone = false;
  const delPromise = queue
    .deleteNote('n1', async (id) => {
      events.push(`delete:${id}`);
    })
    .then(() => {
      deletedDone = true;
    });

  releaseAfterWrite();
  await secondReady;
  await new Promise((r) => setTimeout(r, 15));
  assert.equal(
    deletedDone,
    false,
    'deleteNote must wait until chained in-flight write finishes',
  );

  releaseSecond();
  await Promise.all([d1, d2, delPromise]);
  assert.equal(deletedDone, true);
  assert.deepEqual(events, [
    'write:start:n1:first',
    'write:end:n1:first',
    'write:start:n2:second',
    'write:end:n2:second',
    'delete:n1',
  ]);
});
