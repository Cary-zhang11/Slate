import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createControlSession } from '../src/control-session.mjs';

test('issues an agent lease and invalidates it on human takeover', () => {
  const session = createControlSession();
  const agentLease = session.acquireAgent('host-codex');

  assert.equal(session.validate(agentLease), true);
  const humanLease = session.takeoverByHuman();

  assert.equal(session.validate(agentLease), false);
  assert.equal(session.validate(humanLease), true);
  assert.equal(humanLease.epoch, agentLease.epoch + 1);
});

test('rejects caller-forged lease objects with copied fields', () => {
  const session = createControlSession();
  const issued = session.acquireAgent('host-codex');
  const forged = { ...issued };

  assert.equal(session.validate(forged), false);
  assert.throws(() => session.enqueue(forged, { type: 'tap' }), {
    code: 'STALE_CONTROL_LEASE',
  });
});

test('rejects queued actions after human takeover', () => {
  const session = createControlSession();
  const agentLease = session.acquireAgent('host-codex');
  const queued = session.enqueue(agentLease, { type: 'tap', x: 10, y: 20 });

  session.takeoverByHuman();
  assert.equal(session.takeNext(), null);
  assert.equal(queued.status, 'invalidated');
});

test('rejects a stale lease when adding a new action', () => {
  const session = createControlSession();
  const staleLease = session.acquireAgent('host-codex');
  session.takeoverByHuman();

  assert.throws(() => session.enqueue(staleLease, { type: 'tap' }), {
    code: 'STALE_CONTROL_LEASE',
  });
});

test('detaches queued action data from caller mutation', () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const action = { type: 'tap', point: { x: 10, y: 20 } };
  session.enqueue(lease, action);
  action.point.x = 999;

  assert.equal(session.takeNext().action.point.x, 10);
});

test('does not expose mutable queued actions through enqueue or dequeue tickets', () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const ticket = session.enqueue(lease, { type: 'tap', point: { x: 10, y: 20 } });

  assert.throws(() => { ticket.action.point.x = 999; }, TypeError);
  assert.equal(session.takeNext().action.point.x, 10);
});

test('rejects collection objects in actions instead of exposing mutable payloads', () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');

  assert.throws(() => session.enqueue(lease, {
    type: 'tap',
    metadata: new Map([['target', 'screen']]),
  }), { code: 'INVALID_CONTROL_ACTION' });
});

test('rejects array subclasses without invoking their custom map method', () => {
  let invoked = false;
  class Payload extends Array {
    map() {
      invoked = true;
      return new Map([['target', 'initial']]);
    }
  }
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');

  assert.throws(() => session.enqueue(lease, { data: new Payload(1) }), {
    code: 'INVALID_CONTROL_ACTION',
  });
  assert.equal(invoked, false);
});

test('invalidates an in-flight ticket on human takeover', () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  session.enqueue(lease, { type: 'tap', point: { x: 10, y: 20 } });
  const running = session.takeNext();

  session.takeoverByHuman();
  assert.equal(running.status, 'invalidated');
  assert.equal(running.action, null);
});

test('releases completed execution tickets instead of retaining session history', () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  session.enqueue(lease, { type: 'tap', point: { x: 10, y: 20 } });
  const running = session.takeNext();

  assert.equal(session.complete(running), true);
  assert.equal(running.status, 'completed');
  assert.equal(running.action, null);
  assert.equal(session.complete(running), false);
});

for (const disposition of ['complete', 'takeover-running']) {
  test(`allows collection of action data while retaining ${disposition} tickets`, () => {
    const script = `
      import assert from 'node:assert/strict';
      import { setImmediate } from 'node:timers/promises';
      const { createControlSession } = await import(process.argv[1]);
      function retainTickets() {
        const session = createControlSession();
        const lease = session.acquireAgent('host');
        const receipt = session.enqueue(lease, { payload: { text: 'action data' } });
        const running = session.takeNext();
        const ref = new WeakRef(running.action);
        if (process.argv[2] === 'complete') session.complete(running);
        else session.takeoverByHuman();
        globalThis.retained = { session, receipt, running };
        return ref;
      }
      const ref = retainTickets();
      for (let i = 0; i < 8; i++) {
        await setImmediate();
        globalThis.gc();
      }
      assert.equal(ref.deref(), undefined, 'ticket retained completed/invalidated action');
      assert.ok(globalThis.retained.session);
    `;
    const result = spawnSync(process.execPath, [
      '--expose-gc', '--input-type=module', '-e', script,
      new URL('../src/control-session.mjs', import.meta.url).href,
      disposition,
    ], { encoding: 'utf8', timeout: 10_000, windowsHide: true });
    assert.equal(result.status, 0, result.stderr || String(result.error || ''));
  });
}

test('treats reordered fields as the same active key input', () => {
  const released = [];
  const session = createControlSession({
    releaseInput: input => released.push(input),
  });
  const lease = session.acquireAgent('host-codex');
  session.press(lease, { type: 'key', code: 'KEY_A' });

  assert.throws(() => session.press(lease, { code: 'KEY_A', type: 'key' }), {
    code: 'INPUT_ALREADY_ACTIVE',
  });
  session.takeoverByHuman();
  assert.equal(released.length, 1);
});

test('takeover releases every held input exactly once and clears input state', () => {
  const released = [];
  const session = createControlSession({
    releaseInput: input => released.push(input),
  });
  const lease = session.acquireAgent('host-codex');
  session.press(lease, { type: 'key', code: 'KEY_A' });
  session.press(lease, { type: 'touch', pointerId: 2 });

  session.takeoverByHuman();
  session.takeoverByHuman();

  assert.deepEqual(released, [
    { type: 'key', code: 'KEY_A' },
    { type: 'touch', pointerId: 2 },
  ]);
  assert.equal(session.activeInputCount, 0);
});

test('retains failed releases for retry without restoring stale control', () => {
  const attempted = [];
  let failKeyRelease = true;
  const session = createControlSession({
    releaseInput(input) {
      attempted.push(input.type === 'key' ? input.code : `touch:${input.pointerId}`);
      if (input.code === 'KEY_A' && failKeyRelease) {
        failKeyRelease = false;
        throw new Error('adapter release failed');
      }
    },
  });
  const lease = session.acquireAgent('host-codex');
  session.press(lease, { type: 'key', code: 'KEY_A' });
  session.press(lease, { type: 'touch', pointerId: 2 });

  assert.throws(() => session.takeoverByHuman(), {
    code: 'INPUT_RELEASE_FAILED',
  });
  assert.equal(attempted.length, 2);
  assert.equal(session.validate(lease), false);
  assert.equal(session.activeInputCount, 1);
  assert.equal(session.retryInputReleases(), 1);
  assert.deepEqual(attempted, ['KEY_A', 'touch:2', 'KEY_A']);
  assert.equal(session.activeInputCount, 0);
});

test('does not let an agent acquire a second active lease', () => {
  const session = createControlSession();
  session.acquireAgent('host-codex');

  assert.throws(() => session.acquireAgent('host-claude'), {
    code: 'CONTROL_ALREADY_LEASED',
  });
});

test('validates input-release callback before any lease can be acquired', () => {
  assert.throws(() => createControlSession({ releaseInput: null }), TypeError);
});

test('reuses an operation result for the same caller, id, and parameters', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let executions = 0;
  const execute = async () => {
    executions += 1;
    return { status: 'completed', value: 'accepted' };
  };

  const first = await session.executeOperation({
    lease,
    callerId: 'grant-1',
    operationId: 'op-1',
    action: { type: 'tap', point: { x: 10, y: 20 } },
    execute,
  });
  const duplicate = await session.executeOperation({
    lease,
    callerId: 'grant-1',
    operationId: 'op-1',
    action: { point: { y: 20, x: 10 }, type: 'tap' },
    execute,
  });

  assert.deepEqual(duplicate, first);
  assert.equal(executions, 1);
});

test('rejects an operation id reused with different parameters', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const execute = async () => ({ status: 'completed' });
  await session.executeOperation({
    lease,
    callerId: 'grant-1',
    operationId: 'op-1',
    action: { type: 'tap', x: 10 },
    execute,
  });

  await assert.rejects(session.executeOperation({
    lease,
    callerId: 'grant-1',
    operationId: 'op-1',
    action: { type: 'tap', x: 11 },
    execute,
  }), { code: 'OPERATION_ID_CONFLICT' });
});

test('does not replay an operation whose execution result is unknown', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let executions = 0;
  const execute = async () => {
    executions += 1;
    throw new Error('transport disconnected after dispatch');
  };
  const request = {
    lease,
    callerId: 'grant-1',
    operationId: 'op-1',
    action: { type: 'tap', x: 10 },
    execute,
  };

  assert.deepEqual(await session.executeOperation(request), {
    status: 'unknown-result',
  });
  assert.deepEqual(await session.executeOperation(request), {
    status: 'unknown-result',
  });
  assert.equal(executions, 1);
});

test('scopes operation ids to the caller grant', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let executions = 0;
  const execute = async () => {
    executions += 1;
    return { status: 'completed' };
  };
  const action = { type: 'tap', x: 10 };

  await session.executeOperation({
    lease, callerId: 'grant-1', operationId: 'op-1', action, execute,
  });
  await session.executeOperation({
    lease, callerId: 'grant-2', operationId: 'op-1', action, execute,
  });

  assert.equal(executions, 2);
});

function operation(lease, overrides = {}) {
  return {
    lease, callerId: 'grant-1', operationId: 'op-1',
    action: { type: 'tap', x: 10 },
    execute: async () => ({ status: 'completed' }),
    ...overrides,
  };
}

test('rejects operation submission without a valid agent lease', async () => {
  const session = createControlSession();
  let dispatched = false;
  await assert.rejects(session.executeOperation(operation(null, {
    execute() { dispatched = true; return { status: 'completed' }; },
  })), { code: 'STALE_CONTROL_LEASE' });
  assert.equal(dispatched, false);
});

test('takeover cancels an operation queued before its dispatch microtask', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let dispatched = false;
  const result = session.executeOperation(operation(lease, {
    execute() { dispatched = true; return { status: 'completed' }; },
  }));
  session.takeoverByHuman();
  assert.deepEqual(await result, { status: 'cancelled' });
  assert.equal(dispatched, false);
});

test('takeover settles dispatched operations as unknown even if the executor never returns', { timeout: 1000 }, async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let resolveLate;
  let markStarted;
  const started = new Promise(resolve => { markStarted = resolve; });
  const request = operation(lease, {
    execute() {
      markStarted();
      return new Promise(resolve => { resolveLate = resolve; });
    },
  });
  const result = session.executeOperation(request);
  await started;
  session.takeoverByHuman();
  assert.deepEqual(await result, { status: 'unknown-result' });
  resolveLate({ status: 'completed' });
  const nextLease = session.acquireAgent('host-codex');
  assert.deepEqual(await session.executeOperation({ ...request, lease: nextLease }), {
    status: 'unknown-result',
  });
});

test('concurrent duplicates dispatch once and return detached immutable results', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let executions = 0;
  const response = { status: 'completed', value: { x: 10 } };
  const request = operation(lease, {
    execute() { executions += 1; return response; },
  });
  const [first, duplicate] = await Promise.all([
    session.executeOperation(request), session.executeOperation(request),
  ]);
  response.value.x = 99;
  assert.equal(executions, 1);
  assert.equal(first.value.x, 10);
  assert.equal(duplicate.value.x, 10);
  assert.throws(() => { duplicate.value.x = 100; }, TypeError);
});

test('ledger capacity rejects new ids without evicting uncertain operations', async () => {
  const session = createControlSession({ maxOperations: 1 });
  const lease = session.acquireAgent('host-codex');
  const request = operation(lease, { execute() { throw new Error('disconnected'); } });
  assert.deepEqual(await session.executeOperation(request), { status: 'unknown-result' });
  await assert.rejects(session.executeOperation({
    ...request, operationId: 'op-2',
  }), { code: 'OPERATION_CAPACITY' });
  assert.deepEqual(await session.executeOperation(request), { status: 'unknown-result' });
});

test('cancels a queued operation directly without relying on AbortSignal dispatch', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let executions = 0;
  const result = session.executeOperation(operation(lease, {
    execute() { executions += 1; return { status: 'completed' }; },
  }));

  assert.equal(session.cancelOperation({ callerId: 'grant-1', operationId: 'op-1' }), true);
  assert.deepEqual(await result, { status: 'cancelled' });
  assert.equal(executions, 0);
});

test('direct cancellation settles dispatched work as unknown and ignores its late result', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let resolveLate;
  let markStarted;
  const started = new Promise(resolve => { markStarted = resolve; });
  const result = session.executeOperation(operation(lease, {
    execute() {
      markStarted();
      return new Promise(resolve => { resolveLate = resolve; });
    },
  }));
  await started;

  assert.equal(session.cancelOperation({ callerId: 'grant-1', operationId: 'op-1' }), true);
  assert.deepEqual(await result, { status: 'unknown-result' });
  resolveLate({ status: 'completed' });
  assert.deepEqual(await session.executeOperation(operation(lease)), {
    status: 'unknown-result',
  });
});

test('direct cancellation cannot target another caller grant', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let executions = 0;
  const result = session.executeOperation(operation(lease, {
    execute() {
      executions += 1;
      return new Promise(() => {});
    },
  }));
  await new Promise(resolve => setImmediate(resolve));

  assert.equal(session.cancelOperation({ callerId: 'grant-2', operationId: 'op-1' }), false);
  assert.equal(executions, 1);
  session.takeoverByHuman();
  assert.deepEqual(await result, { status: 'unknown-result' });
});

test('serializes operations for one control session in FIFO order', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const order = [];
  let active = 0;
  let maxActive = 0;
  const execute = async action => {
    active += 1;
    maxActive = Math.max(maxActive, active);
    order.push(`start:${action.id}`);
    await new Promise(resolve => setImmediate(resolve));
    order.push(`end:${action.id}`);
    active -= 1;
    return { status: 'completed' };
  };

  const first = session.executeOperation(operation(lease, {
    operationId: 'op-1', action: { id: 1 }, execute,
  }));
  const second = session.executeOperation(operation(lease, {
    operationId: 'op-2', action: { id: 2 }, execute,
  }));
  const third = session.executeOperation(operation(lease, {
    operationId: 'op-3', action: { id: 3 }, execute,
  }));
  await Promise.all([first, second, third]);

  assert.equal(maxActive, 1);
  assert.deepEqual(order, [
    'start:1', 'end:1',
    'start:2', 'end:2',
    'start:3', 'end:3',
  ]);
});

test('cancelling a later queued operation does not block or cancel earlier work', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let releaseFirst;
  let firstStarted;
  const started = new Promise(resolve => { firstStarted = resolve; });
  let secondExecutions = 0;
  const first = session.executeOperation(operation(lease, {
    operationId: 'op-1',
    execute() {
      firstStarted();
      return new Promise(resolve => { releaseFirst = resolve; });
    },
  }));
  await started;
  const second = session.executeOperation(operation(lease, {
    operationId: 'op-2',
    execute() { secondExecutions += 1; return { status: 'completed' }; },
  }));

  assert.equal(session.cancelOperation({ callerId: 'grant-1', operationId: 'op-2' }), true);
  assert.deepEqual(await second, { status: 'cancelled' });
  releaseFirst({ status: 'completed' });
  assert.deepEqual(await first, { status: 'completed' });
  assert.equal(secondExecutions, 0);
});

test('cancelling the scheduled head does not let its cleanup unlock a later executor', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let active = 0;
  let maxActive = 0;
  const execute = async () => {
    active += 1;
    maxActive = Math.max(maxActive, active);
    await new Promise(resolve => setImmediate(resolve));
    active -= 1;
    return { status: 'completed' };
  };
  const first = session.executeOperation(operation(lease, { execute }));
  session.cancelOperation({ callerId: 'grant-1', operationId: 'op-1' });
  const second = session.executeOperation(operation(lease, {
    operationId: 'op-2', execute,
  }));
  const third = session.executeOperation(operation(lease, {
    operationId: 'op-3', execute,
  }));
  await Promise.all([first, second, third]);
  assert.equal(maxActive, 1);
});

test('dispatched cancellation holds the execution lane until the executor settles', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let releaseFirst;
  let markStarted;
  const started = new Promise(resolve => { markStarted = resolve; });
  const first = session.executeOperation(operation(lease, {
    execute() {
      markStarted();
      return new Promise(resolve => { releaseFirst = resolve; });
    },
  }));
  await started;
  session.cancelOperation({ callerId: 'grant-1', operationId: 'op-1' });
  assert.deepEqual(await first, { status: 'unknown-result' });
  let nextStarted = false;
  const second = session.executeOperation(operation(lease, {
    operationId: 'op-2',
    execute() { nextStarted = true; return { status: 'completed' }; },
  }));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(nextStarted, false);
  releaseFirst({ status: 'completed' });
  assert.deepEqual(await second, { status: 'completed' });
});

test('times out dispatched work without releasing the lane or replaying the operation', async () => {
  let finishExecution;
  const pendingExecution = new Promise(resolve => { finishExecution = resolve; });
  const events = [];
  const session = createControlSession();
  const lease = session.acquireAgent('agent');
  const firstRequest = operation(lease, {
    operationId: 'slow-operation',
    action: { type: 'tap', x: 10, y: 20 },
    timeoutMs: 5,
    execute: async action => {
      events.push(`start:${action.type}`);
      if (action.type === 'tap') await pendingExecution;
      events.push(`end:${action.type}`);
      return { status: 'ok' };
    },
  });
  const first = session.executeOperation(firstRequest);
  const second = session.executeOperation(operation(lease, {
    operationId: 'next-operation',
    action: { type: 'swipe' },
    execute: async action => {
      events.push(`start:${action.type}`);
      events.push(`end:${action.type}`);
      return { status: 'completed' };
    },
  }));

  assert.deepEqual(await first, { status: 'timeout' });
  assert.equal(await session.executeOperation(firstRequest).then(result => result.status), 'timeout');
  assert.deepEqual(events, ['start:tap']);

  finishExecution();
  assert.deepEqual(await second, { status: 'completed' });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(events, ['start:tap', 'end:tap', 'start:swipe', 'end:swipe']);
});

test('rejects invalid operation timeouts before dispatch', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('agent');
  let dispatches = 0;

  for (const timeoutMs of [0, -1, 0.5, Number.NaN, 2_147_483_648]) {
    await assert.rejects(session.executeOperation({
      lease,
      callerId: 'grant',
      operationId: `invalid-${String(timeoutMs)}`,
      action: { type: 'tap' },
      timeoutMs,
      execute: async () => {
        dispatches += 1;
      },
    }), { code: 'INVALID_OPERATION_TIMEOUT' });
  }
  assert.equal(dispatches, 0);
});

test('executor failure reports unknown and lets the next queued operation run', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const first = session.executeOperation(operation(lease, {
    execute() { throw new Error('adapter failed'); },
  }));
  const second = session.executeOperation(operation(lease, {
    operationId: 'op-2',
  }));
  assert.deepEqual(await first, { status: 'unknown-result' });
  assert.deepEqual(await second, { status: 'completed' });
});

test('takeover cancels the old queue and keeps a new lease behind unfinished work', async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  let releaseFirst;
  let markStarted;
  const started = new Promise(resolve => { markStarted = resolve; });
  const first = session.executeOperation(operation(lease, {
    execute() {
      markStarted();
      return new Promise(resolve => { releaseFirst = resolve; });
    },
  }));
  await started;
  let oldQueueExecuted = false;
  const queued = session.executeOperation(operation(lease, {
    operationId: 'op-2',
    execute() { oldQueueExecuted = true; return { status: 'completed' }; },
  }));
  session.takeoverByHuman();
  assert.deepEqual(await first, { status: 'unknown-result' });
  assert.deepEqual(await queued, { status: 'cancelled' });
  const nextLease = session.acquireAgent('host-claude');
  let nextStarted = false;
  const next = session.executeOperation(operation(nextLease, {
    callerId: 'grant-2',
    operationId: 'op-3',
    execute() { nextStarted = true; return { status: 'completed' }; },
  }));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(oldQueueExecuted, false);
  assert.equal(nextStarted, false);
  releaseFirst({ status: 'completed' });
  assert.deepEqual(await next, { status: 'completed' });
});

test('rejects nested operation scheduling instead of deadlocking the input lane', { timeout: 1000 }, async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const parent = session.executeOperation(operation(lease, {
    async execute() {
      await assert.rejects(session.executeOperation(operation(lease, {
        operationId: 'nested',
      })), { code: 'REENTRANT_OPERATION' });
      return { status: 'completed' };
    },
  }));
  const next = session.executeOperation(operation(lease, { operationId: 'next' }));

  assert.deepEqual(await parent, { status: 'completed' });
  assert.deepEqual(await next, { status: 'completed' });
});

test('rejects same-session nesting after an asynchronous executor boundary', { timeout: 1000 }, async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const result = await session.executeOperation(operation(lease, {
    async execute() {
      await new Promise(resolve => setImmediate(resolve));
      await assert.rejects(session.executeOperation(operation(lease, {
        operationId: 'nested-after-await',
      })), { code: 'REENTRANT_OPERATION' });
      return { status: 'completed' };
    },
  }));
  assert.deepEqual(result, { status: 'completed' });
});

test('keeps the reentrancy guard local to its own control session', { timeout: 1000 }, async () => {
  const firstSession = createControlSession();
  const secondSession = createControlSession();
  const firstLease = firstSession.acquireAgent('host-codex');
  const secondLease = secondSession.acquireAgent('host-claude');
  const result = await firstSession.executeOperation(operation(firstLease, {
    async execute() {
      const other = await secondSession.executeOperation(operation(secondLease));
      assert.deepEqual(other, { status: 'completed' });
      return { status: 'completed' };
    },
  }));
  assert.deepEqual(result, { status: 'completed' });
});

test('finished executor context does not block later work on an idle independent session', { timeout: 1000 }, async () => {
  const a = createControlSession();
  const b = createControlSession();
  const leaseA = a.acquireAgent('host-a');
  const leaseB = b.acquireAgent('host-b');
  let releaseB;
  let bStarted;
  let bFirst;
  const started = new Promise(resolve => { bStarted = resolve; });
  const aFirst = a.executeOperation(operation(leaseA, {
    execute() {
      bFirst = b.executeOperation(operation(leaseB, {
        execute() {
          bStarted();
          return new Promise(resolve => { releaseB = resolve; });
        },
      }));
      return { status: 'completed' };
    },
  }));
  await aFirst;
  await started;
  const bSecond = b.executeOperation(operation(leaseB, {
    operationId: 'b-second',
    async execute() {
      await assert.doesNotReject(a.executeOperation(operation(leaseA, {
        operationId: 'a-second',
      })));
      return { status: 'completed' };
    },
  }));
  releaseB({ status: 'completed' });
  assert.deepEqual(await bFirst, { status: 'completed' });
  assert.deepEqual(await bSecond, { status: 'completed' });
});

test('rejects same-session nesting in a returned thenable', { timeout: 1000 }, async () => {
  const session = createControlSession();
  const lease = session.acquireAgent('host-codex');
  const result = await session.executeOperation(operation(lease, {
    execute() {
      return {
        then(resolve, reject) {
          assert.rejects(session.executeOperation(operation(lease, {
            operationId: 'thenable-child',
          })), { code: 'REENTRANT_OPERATION' })
            .then(() => resolve({ status: 'completed' }), reject);
        },
      };
    },
  }));
  assert.deepEqual(result, { status: 'completed' });
});
