const transitions = Object.freeze({
  queued: new Set(['running', 'cancelled']),
  running: new Set(['succeeded', 'failed', 'cancelled', 'unknown-result']),
  succeeded: new Set(),
  failed: new Set(),
  cancelled: new Set(),
  'unknown-result': new Set(),
});

function failure(code, message) {
  return Object.assign(new Error(message), { code });
}

function cloneJson(value, seen = new Set()) {
  if (value === null || typeof value === 'string' || typeof value === 'boolean') {
    return value;
  }
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value !== 'object' || seen.has(value)) {
    throw failure('INVALID_TASK_DATA', 'Task data must be finite JSON data');
  }

  const isArray = Array.isArray(value);
  const prototype = Object.getPrototypeOf(value);
  if (isArray ? prototype !== Array.prototype
    : prototype !== Object.prototype && prototype !== null) {
    throw failure('INVALID_TASK_DATA', 'Task data must not contain class instances');
  }

  seen.add(value);
  const keys = Object.keys(value);
  if (isArray && (keys.length !== value.length
    || keys.some((key, index) => key !== String(index)))) {
    seen.delete(value);
    throw failure('INVALID_TASK_DATA', 'Task data must not contain sparse or extended arrays');
  }
  const copy = isArray ? [] : {};
  for (const key of keys) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (!descriptor || !Object.hasOwn(descriptor, 'value')) {
      seen.delete(value);
      throw failure('INVALID_TASK_DATA', 'Task data must not contain accessor properties');
    }
    Object.defineProperty(copy, key, {
      value: cloneJson(descriptor.value, seen),
      enumerable: true,
      configurable: true,
      writable: true,
    });
  }
  seen.delete(value);
  return copy;
}

function freezeTree(value) {
  if (value && typeof value === 'object' && !Object.isFrozen(value)) {
    Object.freeze(value);
    for (const child of Object.values(value)) freezeTree(child);
  }
  return value;
}

export function createTaskRegistry({
  createId = () => globalThis.crypto.randomUUID(),
  now = Date.now,
} = {}) {
  if (typeof createId !== 'function' || typeof now !== 'function') {
    throw failure('INVALID_TASK_REGISTRY', 'createId and now must be functions');
  }

  const tasks = new Map();

  function ownedTask(taskId, callerId) {
    if (typeof taskId !== 'string' || typeof callerId !== 'string') {
      throw failure('TASK_NOT_FOUND', 'Task was not found for this caller');
    }
    const task = tasks.get(taskId);
    if (!task || task.callerId !== callerId) {
      throw failure('TASK_NOT_FOUND', 'Task was not found for this caller');
    }
    return task;
  }

  function publish(task) {
    return freezeTree({
      id: task.id,
      callerId: task.callerId,
      kind: task.kind,
      targetSessionId: task.targetSessionId,
      parameters: cloneJson(task.parameters),
      state: task.state,
      createdAt: task.createdAt,
      updatedAt: task.updatedAt,
      result: task.result === null ? null : cloneJson(task.result),
      error: task.error === null ? null : cloneJson(task.error),
    });
  }

  return Object.freeze({
    create({ callerId, kind, targetSessionId = null, parameters = {} } = {}) {
      if (typeof callerId !== 'string' || callerId.trim() === ''
        || typeof kind !== 'string' || kind.trim() === ''
        || (targetSessionId !== null
          && (typeof targetSessionId !== 'string' || targetSessionId.trim() === ''))) {
        throw failure('INVALID_TASK_DATA', 'callerId, kind, and targetSessionId are invalid');
      }
      const id = createId();
      if (typeof id !== 'string' || id.trim() === '' || tasks.has(id)) {
        throw failure('TASK_ID_COLLISION', 'Task ID is invalid or already in use');
      }
      const timestamp = now();
      if (!Number.isFinite(timestamp)) {
        throw failure('INVALID_TASK_DATA', 'Task timestamp must be finite');
      }
      const task = {
        id,
        callerId: callerId.trim(),
        kind: kind.trim(),
        targetSessionId,
        parameters: cloneJson(parameters),
        state: 'queued',
        createdAt: timestamp,
        updatedAt: timestamp,
        result: null,
        error: null,
      };
      tasks.set(id, task);
      return publish(task);
    },

    get(taskId, callerId) {
      return publish(ownedTask(taskId, callerId));
    },

    transition(taskId, callerId, nextState, { result = null, error = null } = {}) {
      const task = ownedTask(taskId, callerId);
      if (!transitions[task.state]?.has(nextState)) {
        throw failure('INVALID_TASK_TRANSITION', 'Task state transition is not allowed');
      }
      if (nextState !== 'succeeded' && result !== null) {
        throw failure('INVALID_TASK_TRANSITION', 'Only succeeded tasks can contain a result');
      }
      if (nextState === 'failed' && error === null) {
        throw failure('INVALID_TASK_TRANSITION', 'Failed tasks require structured error details');
      }
      if (nextState !== 'failed' && error !== null) {
        throw failure('INVALID_TASK_TRANSITION', 'Only failed tasks can contain error details');
      }

      const nextResult = result === null ? null : cloneJson(result);
      const nextError = error === null ? null : cloneJson(error);
      const updatedAt = now();
      if (!Number.isFinite(updatedAt)) {
        throw failure('INVALID_TASK_DATA', 'Task timestamp must be finite');
      }
      task.state = nextState;
      task.updatedAt = updatedAt;
      task.result = nextResult;
      task.error = nextError;
      return publish(task);
    },

    list(callerId) {
      if (typeof callerId !== 'string' || callerId.trim() === '') {
        throw failure('INVALID_TASK_DATA', 'callerId must be a non-empty string');
      }
      return Object.freeze(
        [...tasks.values()]
          .filter(task => task.callerId === callerId)
          .map(publish),
      );
    },
  });
}
