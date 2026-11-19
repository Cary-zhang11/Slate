import test from 'node:test';
import assert from 'node:assert/strict';
import { createTaskRegistry } from '../src/task-registry.mjs';

function setup() {
  let nextId = 0;
  return createTaskRegistry({
    createId: () => `task-${++nextId}`,
    now: () => 1234,
  });
}

test('creates queued tasks with immutable owner and task identity', () => {
  const registry = setup();
  const task = registry.create({
    callerId: 'grant-a',
    kind: 'build-install',
    targetSessionId: 'session-1',
    parameters: { module: 'app', variant: 'debug' },
  });

  assert.deepEqual(task, {
    id: 'task-1',
    callerId: 'grant-a',
    kind: 'build-install',
    targetSessionId: 'session-1',
    parameters: { module: 'app', variant: 'debug' },
    state: 'queued',
    createdAt: 1234,
    updatedAt: 1234,
    result: null,
    error: null,
  });
  assert.ok(Object.isFrozen(task));
  assert.ok(Object.isFrozen(task.parameters));
  assert.equal(registry.get('task-1', 'grant-a').id, 'task-1');
});

test('does not disclose a task to another caller or allow cross-caller cancellation', () => {
  const registry = setup();
  registry.create({ callerId: 'grant-a', kind: 'record', parameters: {} });

  assert.throws(() => registry.get('task-1', 'grant-b'), {
    code: 'TASK_NOT_FOUND',
  });
  assert.throws(() => registry.transition('task-1', 'grant-b', 'cancelled'), {
    code: 'TASK_NOT_FOUND',
  });
  assert.equal(registry.get('task-1', 'grant-a').state, 'queued');
});

test('accepts only valid task state transitions', () => {
  const registry = setup();
  registry.create({ callerId: 'grant-a', kind: 'build', parameters: {} });

  assert.throws(() => registry.transition('task-1', 'grant-a', 'succeeded'), {
    code: 'INVALID_TASK_TRANSITION',
  });
  assert.equal(registry.transition('task-1', 'grant-a', 'running').state, 'running');
  assert.throws(() => registry.transition('task-1', 'grant-a', 'queued'), {
    code: 'INVALID_TASK_TRANSITION',
  });
  assert.equal(registry.transition('task-1', 'grant-a', 'succeeded', {
    result: { artifactId: 'artifact-1' },
  }).state, 'succeeded');
  assert.throws(() => registry.transition('task-1', 'grant-a', 'failed'), {
    code: 'INVALID_TASK_TRANSITION',
  });
});

test('detaches task parameters and terminal result from caller mutation', () => {
  const registry = setup();
  const parameters = { args: ['assembleDebug'] };
  registry.create({ callerId: 'grant-a', kind: 'build', parameters });
  parameters.args[0] = 'deleteAll';
  assert.deepEqual(registry.get('task-1', 'grant-a').parameters, {
    args: ['assembleDebug'],
  });

  const result = { artifact: { path: 'app-debug.apk' } };
  registry.transition('task-1', 'grant-a', 'running');
  registry.transition('task-1', 'grant-a', 'succeeded', { result });
  result.artifact.path = 'changed.apk';
  assert.equal(
    registry.get('task-1', 'grant-a').result.artifact.path,
    'app-debug.apk',
  );
});

test('requires failure details for failed tasks and prevents terminal mutation', () => {
  const registry = setup();
  registry.create({ callerId: 'grant-a', kind: 'build', parameters: {} });
  registry.transition('task-1', 'grant-a', 'running');

  assert.throws(() => registry.transition('task-1', 'grant-a', 'failed'), {
    code: 'INVALID_TASK_TRANSITION',
  });
  registry.transition('task-1', 'grant-a', 'failed', {
    error: { code: 'BUILD_FAILED', message: 'Build failed' },
  });
  assert.throws(() => registry.transition('task-1', 'grant-a', 'succeeded'), {
    code: 'INVALID_TASK_TRANSITION',
  });
});

test('rejects terminal payloads on nonterminal task transitions', () => {
  const registry = setup();
  registry.create({ callerId: 'grant-a', kind: 'build', parameters: {} });

  assert.throws(() => registry.transition('task-1', 'grant-a', 'running', {
    result: { artifactId: 'artifact-1' },
  }), { code: 'INVALID_TASK_TRANSITION' });
  assert.equal(registry.get('task-1', 'grant-a').state, 'queued');
});

test('allows error payloads only for failed tasks', () => {
  for (const nextState of ['queued', 'running', 'succeeded', 'cancelled', 'unknown-result']) {
    const registry = setup();
    registry.create({ callerId: 'grant-a', kind: 'build', parameters: {} });
    if (nextState !== 'queued') {
      registry.transition('task-1', 'grant-a', 'running');
    }

    assert.throws(() => registry.transition('task-1', 'grant-a', nextState, {
      error: { code: 'BUILD_FAILED', message: 'Build failed' },
      ...(nextState === 'succeeded' ? { result: { artifact: 'app.apk' } } : {}),
    }), { code: 'INVALID_TASK_TRANSITION' });
  }
});

test('keeps task state unchanged when the clock fails during transition', () => {
  let calls = 0;
  const registry = createTaskRegistry({
    createId: () => 'task-1',
    now: () => {
      calls += 1;
      if (calls > 1) throw new Error('clock unavailable');
      return 1234;
    },
  });
  registry.create({ callerId: 'grant-a', kind: 'build', parameters: {} });

  assert.throws(() => registry.transition('task-1', 'grant-a', 'running'), /clock unavailable/);
  assert.equal(registry.get('task-1', 'grant-a').state, 'queued');
});

test('rejects accessor properties and sparse arrays without invoking getters', () => {
  const registry = setup();
  let getterCalls = 0;
  const parameters = {};
  Object.defineProperty(parameters, 'payload', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 'unexpected';
    },
  });

  assert.throws(() => registry.create({
    callerId: 'grant-a',
    kind: 'build',
    parameters,
  }), { code: 'INVALID_TASK_DATA' });
  assert.equal(getterCalls, 0);

  const sparse = [];
  sparse.length = 1;
  assert.throws(() => registry.create({
    callerId: 'grant-a',
    kind: 'build',
    parameters: { values: sparse },
  }), { code: 'INVALID_TASK_DATA' });
});

test('preserves __proto__ as inert JSON data without changing cloned prototypes', () => {
  const registry = setup();
  const parameters = JSON.parse('{"__proto__":{"admin":true}}');
  const task = registry.create({
    callerId: 'grant-a',
    kind: 'build',
    parameters,
  });

  assert.equal(Object.getPrototypeOf(task.parameters), Object.prototype);
  assert.deepEqual(task.parameters.__proto__, { admin: true });
  assert.equal(Object.hasOwn(task.parameters, '__proto__'), true);
});
