function failure(code, message) {
  return Object.assign(new Error(message), { code });
}

export function createHostContext({ hostId, resolveSession } = {}) {
  if (typeof hostId !== 'string' || hostId.trim() === ''
    || typeof resolveSession !== 'function') {
    throw failure('INVALID_HOST_CONTEXT', 'hostId and resolveSession are required');
  }

  let defaultTarget = null;

  function resolveTarget(sessionId = defaultTarget) {
    if (typeof sessionId !== 'string' || sessionId.trim() === '') {
      throw failure('TARGET_REQUIRED', 'An explicit or host-default session target is required');
    }
    const session = resolveSession(sessionId);
    if (!session) {
      throw failure('TARGET_UNAVAILABLE', 'The requested device session is unavailable');
    }
    return session;
  }

  return Object.freeze({
    hostId,
    setDefaultTarget(sessionId) {
      resolveTarget(sessionId);
      defaultTarget = sessionId;
    },
    clearDefaultTarget() {
      defaultTarget = null;
    },
    resolveTarget,
    get defaultTarget() {
      return defaultTarget;
    },
  });
}
