// Invoke an explicitly selected isolated Tauri app through its loopback WebView CDP endpoint.
// No UI input, app launch, database writes, model lookup, or generation on import/connect.
const fs = require('node:fs');
const path = require('node:path');
const { randomUUID } = require('node:crypto');

const MAX_TIMEOUT = 180_000;
const timeoutValue = (value, fallback) => {
  const result = value ?? fallback;
  if (!Number.isInteger(result) || result < 5_000 || result > MAX_TIMEOUT) throw new Error('timeoutMs must be between 5000 and 180000');
  return result;
};
const samePath = (a, b) => typeof a === 'string' && typeof b === 'string'
  && path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
const errorText = error => error instanceof Error ? error.message : String(error);

async function connect(options = {}) {
  if (typeof options.sessionDir !== 'string' || !options.sessionDir.trim()
      || typeof options.expectedIdentifier !== 'string' || !options.expectedIdentifier.trim()) {
    throw new Error('Explicit sessionDir and expectedIdentifier are required; no default app is selected');
  }
  const sessionDir = fs.realpathSync(path.resolve(options.sessionDir));
  const record = JSON.parse(fs.readFileSync(path.join(sessionDir, 'process.json'), 'utf8'));
  const isolation = JSON.parse(fs.readFileSync(path.join(sessionDir, 'isolation.json'), 'utf8'));
  const expectedIdentifier = options.expectedIdentifier;
  const productionIdentifier = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'src-tauri', 'tauri.conf.json'), 'utf8')).identifier;
  const expectedDatabase = path.resolve(isolation.expectedDatabase);
  const withinSession = filename => {
    const relative = path.relative(sessionDir, fs.realpathSync(filename));
    return relative !== '' && !relative.startsWith(`..${path.sep}`) && relative !== '..' && !path.isAbsolute(relative);
  };
  if (record.identifier !== expectedIdentifier || isolation.identifier !== expectedIdentifier
      || expectedIdentifier === productionIdentifier
      || !withinSession(expectedDatabase) || !withinSession(record.exePath)
      || !Number.isInteger(record.debugPort) || record.debugPort < 1024 || record.debugPort > 65535) {
    throw new Error('Refusing a non-isolated desktop target');
  }
  const settings = JSON.parse(fs.readFileSync(isolation.settingsPath, 'utf8'));
  if (!samePath(settings.databasePath, expectedDatabase) || settings.copyLegacyDataOnFirstRun) {
    throw new Error('Isolated settings no longer target the expected smoke database');
  }
  const targets = await fetch(`http://127.0.0.1:${record.debugPort}/json/list`, {
    signal: AbortSignal.timeout(10_000), redirect: 'error',
  }).then(response => { if (!response.ok) throw new Error(`CDP HTTP ${response.status}`); return response.json(); });
  const pages = targets.filter(target => target.type === 'page' && target.webSocketDebuggerUrl);
  if (pages.length !== 1 || new URL(pages[0].url).origin !== 'http://tauri.localhost') {
    throw new Error('Expected exactly one local Tauri WebView page');
  }
  const wsUrl = new URL(pages[0].webSocketDebuggerUrl);
  if (wsUrl.protocol !== 'ws:' || wsUrl.hostname !== '127.0.0.1' || Number(wsUrl.port) !== record.debugPort
      || wsUrl.username || wsUrl.password) throw new Error('CDP WebSocket is not the expected loopback endpoint');
  const ws = new WebSocket(wsUrl);
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => { ws.close(); reject(new Error('CDP connection timeout')); }, 10_000);
    ws.addEventListener('open', () => { clearTimeout(timer); resolve(); }, { once: true });
    ws.addEventListener('error', () => { clearTimeout(timer); reject(new Error('CDP connection failed')); }, { once: true });
  });
  let sequence = 0;
  let closed = false;
  const pending = new Map();
  const activeStreams = new Set();
  const cleanupNamespace = `__yidianNativeApi_${randomUUID().replaceAll('-', '')}`;
  ws.addEventListener('message', event => {
    const message = JSON.parse(event.data);
    const request = pending.get(message.id);
    if (!request) return;
    pending.delete(message.id);
    clearTimeout(request.timer);
    if (message.error) request.reject(new Error(message.error.message || 'CDP request failed'));
    else request.resolve(message.result);
  });
  ws.addEventListener('close', () => {
    closed = true;
    for (const request of pending.values()) {
      clearTimeout(request.timer);
      request.reject(new Error('CDP connection closed; native work may still be running'));
    }
    pending.clear();
  });
  const send = (method, params, timeoutMs) => new Promise((resolve, reject) => {
    if (closed || ws.readyState !== WebSocket.OPEN) return reject(new Error('CDP connection is closed'));
    const id = ++sequence;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error('CDP request timed out; native work may still be running. Do not automatically retry mutations.'));
    }, timeoutMs);
    pending.set(id, { resolve, reject, timer });
    ws.send(JSON.stringify({ id, method, params }));
  });
  const evaluate = async (expression, timeoutMs) => {
    const result = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, timeoutMs);
    if (result.exceptionDetails) {
      const exception = result.exceptionDetails.exception;
      throw new Error(exception?.description || (typeof exception?.value === 'string' && exception.value)
        || result.exceptionDetails.text || 'WebView evaluation failed');
    }
    return result.result?.value;
  };
  const validateCommand = command => {
    if (typeof command !== 'string' || !/^[a-z][a-z0-9_]*$/.test(command)) throw new Error('Expected a native command name');
  };
  async function nativeInvoke(command, payload = {}, callOptions = {}) {
    validateCommand(command);
    const timeoutMs = timeoutValue(callOptions.timeoutMs, options.invokeTimeoutMs ?? 30_000);
    return evaluate(`(async () => {
      let timer;
      try { return await Promise.race([
        window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(payload)}),
        new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('Native invocation timeout; backend work may continue')), ${timeoutMs - 1000}); })
      ]); } catch (error) {
        // Tauri rejects Result::Err as a string. Normalize it inside the WebView
        // so CDP preserves the native message rather than only "Uncaught (in promise)".
        throw new Error(error instanceof Error ? error.message : String(error));
      } finally { clearTimeout(timer); }
    })()`, timeoutMs);
  }
  async function assertLiveIsolation() {
    const system = await nativeInvoke('get_system_state');
    if (!samePath(system.databasePath, expectedDatabase) || !samePath(system.settingsPath, isolation.settingsPath)
        || path.basename(system.appDataDir) !== expectedIdentifier) {
      throw new Error('Live Tauri app does not use the isolated database/settings; command was not sent');
    }
    return system;
  }
  async function invoke(command, payload = {}, callOptions = {}) {
    validateCommand(command);
    const system = await assertLiveIsolation();
    return command === 'get_system_state' ? system : nativeInvoke(command, payload, callOptions);
  }
  async function stream(command, input = {}, callOptions = {}) {
    validateCommand(command);
    if (!input || typeof input !== 'object' || Array.isArray(input)) throw new Error('stream input must be an object');
    await assertLiveIsolation();
    const timeoutMs = timeoutValue(callOptions.timeoutMs, options.streamTimeoutMs ?? MAX_TIMEOUT);
    const token = randomUUID();
    const requestId = input.requestId || `api-${token}`;
    const eventName = `native-api-progress-${token}`;
    const streamInput = { ...input, requestId, progressEventName: eventName };
    activeStreams.add(token);
    try {
      const outcome = await evaluate(`(async () => {
        const api = window.__TAURI_INTERNALS__;
        const namespace = ${JSON.stringify(cleanupNamespace)};
        const token = ${JSON.stringify(token)};
        const requestId = ${JSON.stringify(requestId)};
        const eventName = ${JSON.stringify(eventName)};
        const events = [];
        let callbackId, eventId, timer, finished = false, settle, fail;
        const done = new Promise((resolve, reject) => { settle = resolve; fail = reject; });
        done.catch(() => {});
        const cleanup = async () => {
          clearTimeout(timer);
          if (callbackId !== undefined) { api.unregisterCallback(callbackId); callbackId = undefined; }
          if (eventId !== undefined) {
            const removing = eventId;
            eventId = undefined;
            window.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener(eventName, removing);
            await api.invoke('plugin:event|unlisten', { event: eventName, eventId: removing });
          }
        };
        const registry = window[namespace] ||= {};
        registry[token] = { cleanup, cancel: () => { finished = true; fail(new Error('Native API client closed; backend work may continue')); } };
        const errorText = error => error instanceof Error ? error.message : String(error);
        try {
          callbackId = api.transformCallback(event => {
            const progress = event.payload;
            if (finished || !progress || progress.requestId !== requestId) return;
            if (events.length < 2000) events.push(progress);
            if (progress.stage === 'done') { finished = true; settle(progress.content ?? null); }
            else if (progress.stage === 'error') { finished = true; fail(new Error(progress.error || 'Native stream failed')); }
          });
          timer = setTimeout(() => { finished = true; fail(new Error('Native stream timeout; backend work may continue')); }, ${timeoutMs - 3000});
          const execution = (async () => {
            eventId = await api.invoke('plugin:event|listen', { event: eventName, target: { kind: 'Any' }, handler: callbackId });
            // A delayed listener registration must not start generation after timeout/close.
            if (finished) { await cleanup(); return await done; }
            await api.invoke(${JSON.stringify(command)}, { input: ${JSON.stringify(streamInput)} });
            return await done;
          })();
          const content = await Promise.race([execution, done]);
          return { ok: true, requestId, eventName, content, events };
        } catch (error) {
          return { ok: false, requestId, eventName, error: errorText(error), events };
        } finally {
          try { await cleanup(); } finally { delete registry[token]; if (!Object.keys(registry).length) delete window[namespace]; }
        }
      })()`, timeoutMs);
      if (!outcome?.ok) {
        const error = new Error(outcome?.error || 'Native stream failed');
        error.requestId = requestId;
        error.events = outcome?.events || [];
        throw error;
      }
      delete outcome.ok;
      return outcome;
    } finally { activeStreams.delete(token); }
  }
  async function close() {
    if (closed) return;
    if (activeStreams.size) {
      await evaluate(`(async () => {
        const registry = window[${JSON.stringify(cleanupNamespace)}];
        if (registry) for (const item of Object.values(registry)) { item.cancel(); await item.cleanup(); }
      })()`, 5000).catch(() => {});
    }
    ws.close();
  }
  try {
    const system = await assertLiveIsolation();
    return { invoke, stream, close, system, target: { url: pages[0].url, debugPort: record.debugPort, pid: record.pid } };
  } catch (error) { await close(); throw error; }
}

module.exports = { connect };
if (require.main === module) {
  (async () => {
    const args = process.argv.slice(2);
    if (args.includes('--help') || !args.length) {
      console.log('Read-only connection check:\nnode scripts/desktop-native-api.cjs --session-dir PATH --identifier ISOLATED_APP_ID\nUse require(...).connect({ sessionDir, expectedIdentifier }) for explicit invoke/stream calls.');
      if (!args.length) process.exitCode = 1;
      return;
    }
    const options = {};
    for (let i = 0; i < args.length; i += 2) {
      if (!args[i + 1] || !['--session-dir', '--identifier'].includes(args[i])) throw new Error('Expected --session-dir PATH --identifier ISOLATED_APP_ID');
      options[args[i] === '--session-dir' ? 'sessionDir' : 'expectedIdentifier'] = args[i + 1];
    }
    const api = await connect(options);
    try {
      console.log(JSON.stringify({ connected: true, target: api.target, databasePath: api.system.databasePath,
        vectorModelReady: api.system.vectorModelReady, databaseExists: api.system.databaseExists }, null, 2));
    } finally { await api.close(); }
  })().catch(error => { console.error(errorText(error)); process.exitCode = 1; });
}
