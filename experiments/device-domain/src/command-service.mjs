import { createOperationError, presentOperationError } from './errors.mjs';

function cloneJson(value, seen = new Set()) {
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return value;
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value !== 'object' || seen.has(value)) {
    throw createOperationError({
      code: 'INVALID_ARGUMENT',
      message: 'Command arguments must be finite JSON data',
      source: 'command-service',
      retryable: false,
      recovery: 'Remove unsupported values from the command arguments',
    });
  }
  const array = Array.isArray(value);
  const prototype = Object.getPrototypeOf(value);
  if (array ? prototype !== Array.prototype
    : prototype !== Object.prototype && prototype !== null) {
    throw createOperationError({
      code: 'INVALID_ARGUMENT',
      message: 'Command arguments must use plain JSON objects',
      source: 'command-service',
      retryable: false,
      recovery: 'Replace special objects with plain JSON data',
    });
  }
  seen.add(value);
  const keys = Object.keys(value);
  if (array && (keys.length !== value.length
    || keys.some((key, index) => key !== String(index)))) {
    seen.delete(value);
    throw createOperationError({
      code: 'INVALID_ARGUMENT',
      message: 'Command arguments must not contain sparse or extended arrays',
      source: 'command-service',
      retryable: false,
      recovery: 'Replace sparse arrays with dense JSON arrays',
    });
  }
  const clone = array ? [] : {};
  for (const key of keys) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (!descriptor || !Object.hasOwn(descriptor, 'value')) {
      seen.delete(value);
      throw createOperationError({
        code: 'INVALID_ARGUMENT',
        message: 'Command arguments must not contain accessor properties',
        source: 'command-service',
        retryable: false,
        recovery: 'Replace accessor properties with plain JSON values',
      });
    }
    Object.defineProperty(clone, key, {
      value: cloneJson(descriptor.value, seen),
      enumerable: true,
      configurable: true,
      writable: true,
    });
  }
  seen.delete(value);
  return clone;
}

function freezeTree(value) {
  if (value && typeof value === 'object' && !Object.isFrozen(value)) {
    Object.freeze(value);
    for (const child of Object.values(value)) freezeTree(child);
  }
  return value;
}

function failure(code, message) {
  return Object.assign(new Error(message), { code });
}

function resolveGrant(grantStore, grantToken, callerId) {
  let grant;
  try {
    grant = grantStore.resolve(grantToken);
  } catch {
    throw createOperationError({
      code: 'INTERNAL_ERROR',
      message: 'The command failed',
      source: 'command-service',
      retryable: false,
      recovery: 'Review the activity details and retry only after checking device state',
    });
  }
  if (!grant || grant.ownerId !== callerId) {
    throw createOperationError({
      code: 'PERMISSION_REQUIRED',
      message: 'A valid caller grant is required',
      source: 'command-service',
      retryable: false,
      recovery: 'Create or renew the local permission grant in the desktop app',
    });
  }
  return grant;
}

export function createCommandService({
  resolveSession,
  resolveLease,
  grantStore,
  commands,
} = {}) {
  if (typeof resolveSession !== 'function' || !commands || typeof commands !== 'object'
    || Array.isArray(commands) || typeof grantStore?.resolve !== 'function') {
    throw failure(
      'INVALID_COMMAND_SERVICE',
      'A session resolver, grant store, and command map are required',
    );
  }

  const registry = new Map();
  for (const [name, definition] of Object.entries(commands)) {
    if (name.trim() === '' || !definition || typeof definition !== 'object'
      || typeof definition.scope !== 'string' || definition.scope.trim() === ''
      || typeof definition.execute !== 'function'
      || typeof definition.mutating !== 'boolean') {
      throw failure('INVALID_COMMAND_SERVICE', `Command definition is invalid: ${name}`);
    }
    registry.set(name, Object.freeze({
      scope: definition.scope,
      execute: definition.execute,
      mutating: definition.mutating === true,
    }));
  }
  if ([...registry.values()].some(command => command.mutating)
    && typeof resolveLease !== 'function') {
    throw failure('INVALID_COMMAND_SERVICE', 'Mutating commands require a lease resolver');
  }

  return Object.freeze({
    async invoke({ surface, grantToken, callerId, sessionId, name, operationId, args = {} } = {}) {
      if (!['gui', 'mcp'].includes(surface)
        || typeof name !== 'string' || name.trim() === ''
        || typeof sessionId !== 'string' || sessionId.trim() === ''
        || !args || typeof args !== 'object' || Array.isArray(args)) {
        throw createOperationError({
          code: 'INVALID_ARGUMENT',
          message: 'Command name, explicit session, and object arguments are required',
          source: 'command-service',
          retryable: false,
          recovery: 'Correct the command input and select a device session',
        });
      }

      const grant = resolveGrant(grantStore, grantToken, callerId);

      const command = registry.get(name);
      if (!command) {
        throw createOperationError({
          code: 'INVALID_ARGUMENT',
          message: 'The requested command is not available',
          source: 'command-service',
          retryable: false,
          recovery: 'Choose a command from the current capability list',
        });
      }

      if (!grant.scopes.includes(command.scope) || !grant.sessions.includes(sessionId)) {
        throw createOperationError({
          code: 'PERMISSION_REQUIRED',
          message: 'The caller grant does not allow this command or device session',
          source: 'command-service',
          retryable: false,
          recovery: 'Request the required scope and explicit device-session access',
        });
      }

      let session;
      try {
        session = resolveSession(sessionId);
      } catch {
        throw createOperationError({
          code: 'INTERNAL_ERROR',
          message: 'The command failed',
          source: 'command-service',
          retryable: false,
          recovery: 'Review the activity details and retry only after checking device state',
        });
      }
      if (!session) {
        const error = createOperationError({
          code: 'DEVICE_NOT_FOUND',
          message: 'The requested device session is unavailable',
          source: 'command-service',
          retryable: true,
          recovery: 'Refresh connected devices and select an available session',
        });
        return presentOperationError(error, surface);
      }

      if (command.mutating) {
        if (typeof operationId !== 'string' || operationId.trim() === ''
          || !session.controlSession
          || typeof session.controlSession.executeOperation !== 'function') {
          throw createOperationError({
            code: 'INVALID_ARGUMENT',
            message: 'Mutating commands require an operationId and controllable session',
            source: 'command-service',
            retryable: false,
            recovery: 'Provide a unique operationId and select a controllable device session',
          });
        }

        let lease;
        try {
          lease = resolveLease({ callerId, sessionId, session });
        } catch {
          throw createOperationError({
            code: 'PERMISSION_REQUIRED',
            message: 'A valid control lease is required',
            source: 'command-service',
            retryable: false,
            recovery: 'Acquire a control lease after confirming no human currently owns control',
          });
        }

        const detachedArgs = freezeTree(cloneJson(args));
        return session.controlSession.executeOperation({
          lease,
          callerId,
          operationId,
          action: { command: name, args: detachedArgs },
          execute: async (_action, operation) => {
            if (!operation.active) return { status: 'cancelled' };
            try {
              const currentGrant = grantStore.resolve(grantToken);
              if (currentGrant !== grant || currentGrant.ownerId !== callerId) {
                return { status: 'cancelled' };
              }
            } catch {
              return { status: 'cancelled' };
            }
            return command.execute(Object.freeze({
              callerId,
              session,
              args: detachedArgs,
            }));
          },
        });
      }

      try {
        const detachedArgs = freezeTree(cloneJson(args));
        const result = await command.execute(Object.freeze({
          callerId,
          session,
          args: detachedArgs,
        }));
        return result;
      } catch {
        const error = createOperationError({
          code: 'INTERNAL_ERROR',
          message: 'The command failed',
          source: 'command-service',
          retryable: false,
          recovery: 'Review the activity details and retry only after checking device state',
        });
        return presentOperationError(error, surface);
      }
    },

    cancelOperation({ surface, grantToken, callerId, sessionId, operationId } = {}) {
      if (!['gui', 'mcp'].includes(surface)
        || typeof operationId !== 'string' || operationId.trim() === ''
        || typeof callerId !== 'string' || callerId.trim() === '') {
        throw createOperationError({
          code: 'INVALID_ARGUMENT',
          message: 'A caller identity and operationId are required',
          source: 'command-service',
          retryable: false,
          recovery: 'Provide the active caller grant and application operationId',
        });
      }
      const grant = resolveGrant(grantStore, grantToken, callerId);
      if (!grant.scopes.includes('device.input') || !grant.sessions.includes(sessionId)) {
        throw createOperationError({
          code: 'PERMISSION_REQUIRED',
          message: 'The caller grant does not allow cancellation for this device session',
          source: 'command-service',
          retryable: false,
          recovery: 'Request device.input scope and explicit device-session access',
        });
      }
      let session;
      try {
        session = resolveSession(sessionId);
      } catch {
        throw createOperationError({
          code: 'INTERNAL_ERROR',
          message: 'The command failed',
          source: 'command-service',
          retryable: false,
          recovery: 'Review the activity details and retry only after checking device state',
        });
      }
      if (!session?.controlSession
        || typeof session.controlSession.cancelOperation !== 'function') {
        return false;
      }
      return session.controlSession.cancelOperation({
        callerId,
        operationId,
      });
    },
  });
}
