const assert = require('node:assert/strict');
const { test } = require('node:test');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const { connect } = require('../../scripts/desktop-native-api.cjs');

function fixture() {
  const parent = path.resolve(__dirname, '../../.codex-tmp');
  fs.mkdirSync(parent, { recursive: true });
  const sessionDir = fs.mkdtempSync(path.join(parent, 'native-api-unit-'));
  const expectedIdentifier = 'com.generic.simulator.desktop.test-native-api';
  const databasePath = path.join(sessionDir, 'test.db');
  const exePath = path.join(sessionDir, 'app.exe');
  const settingsPath = path.join(sessionDir, 'settings.json');
  fs.writeFileSync(databasePath, '');
  fs.writeFileSync(exePath, '');
  const write = (file, value) => fs.writeFileSync(path.join(sessionDir, file), JSON.stringify(value));
  write('settings.json', { databasePath, copyLegacyDataOnFirstRun: false });
  write('isolation.json', { identifier: expectedIdentifier, expectedDatabase: databasePath, settingsPath });
  write('process.json', { identifier: expectedIdentifier, exePath, debugPort: 39221, pid: 123 });
  const system = { databasePath, settingsPath, appDataDir: path.join(sessionDir, expectedIdentifier) };
  const callbacks = new Map(), listeners = new Map(), commands = [];
  let callbackSequence = 0, eventSequence = 0;
  const window = {
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: (_, id) => listeners.delete(id) },
    __TAURI_INTERNALS__: {
      transformCallback(fn) { callbacks.set(++callbackSequence, fn); return callbackSequence; },
      unregisterCallback(id) { callbacks.delete(id); },
      async invoke(command, payload) {
        commands.push(command);
        if (command === 'get_system_state') return { ...system };
        if (command === 'list_worldbook_versions') return [];
        if (command === 'rejected_turn') throw '当前目标没有可用交互动作';
        if (command === 'plugin:event|listen') { listeners.set(++eventSequence, payload); return eventSequence; }
        if (command === 'plugin:event|unlisten') { listeners.delete(payload.eventId); return; }
        if (command === 'test_stream' || command === 'test_error') {
          const { requestId, progressEventName } = payload.input;
          const listener = [...listeners.values()].find(item => item.event === progressEventName);
          queueMicrotask(() => callbacks.get(listener.handler)?.({ payload: {
            requestId, stage: command === 'test_stream' ? 'done' : 'error',
            content: '{"ok":true}', error: 'fixture failure',
          } }));
          return requestId;
        }
        throw new Error('Unexpected fixture command');
      },
    },
  };
  const originalFetch = global.fetch, originalSocket = global.WebSocket;
  const target = { type: 'page', url: 'http://tauri.localhost/', webSocketDebuggerUrl: 'ws://127.0.0.1:39221/devtools/page/test' };
  global.fetch = async () => ({ ok: true, json: async () => [target] });
  global.WebSocket = class extends EventTarget {
    static OPEN = 1;
    readyState = 0;
    constructor() { super(); queueMicrotask(() => { this.readyState = 1; this.dispatchEvent(new Event('open')); }); }
    send(message) {
      const request = JSON.parse(message);
      Promise.resolve().then(() => vm.runInNewContext(request.params.expression, { window, setTimeout, clearTimeout, Error }))
        .then(value => this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ id: request.id, result: { result: { value } } }) })),
          error => this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ id: request.id, result: { exceptionDetails: { text: error.message } } }) })));
    }
    close() { this.readyState = 3; this.dispatchEvent(new Event('close')); }
  };
  return { options: { sessionDir, expectedIdentifier }, system, commands, callbacks, listeners, target,
    dispose() {
      global.fetch = originalFetch; global.WebSocket = originalSocket;
      const resolved = fs.realpathSync(sessionDir);
      if (path.dirname(resolved) !== fs.realpathSync(parent) || !path.basename(resolved).startsWith('native-api-unit-')) {
        throw new Error('Refusing to remove unexpected test fixture directory');
      }
      fs.rmSync(resolved, { recursive: true });
    },
  };
}

test('connecting requires explicit isolation options and performs only a system read', async () => {
  await assert.rejects(connect(), /Explicit sessionDir/);
  const f = fixture();
  try {
    const api = await connect(f.options);
    assert.deepEqual(f.commands, ['get_system_state']);
    await api.close();
  } finally { f.dispose(); }
});

test('rejects a remote debugger and a production identifier before invoking commands', async () => {
  const f = fixture();
  try {
    await assert.rejects(connect({ ...f.options, expectedIdentifier: 'com.generic.simulator.desktop' }), /non-isolated/);
    f.target.webSocketDebuggerUrl = 'ws://example.com:39221/devtools/page/test';
    await assert.rejects(connect(f.options), /loopback/);
    assert.deepEqual(f.commands, []);
  } finally { f.dispose(); }
});

test('rechecks the live database before each command and refuses a changed data target', async () => {
  const f = fixture();
  try {
    const api = await connect(f.options);
    f.system.databasePath = path.join(f.options.sessionDir, 'another.db');
    await assert.rejects(api.invoke('list_worldbook_versions'), /command was not sent/);
    assert.deepEqual(f.commands, ['get_system_state', 'get_system_state']);
    await api.close();
  } finally { f.dispose(); }
});

test('stream completion preserves content and removes the native listener and callback', async () => {
  const f = fixture();
  try {
    const api = await connect(f.options);
    const outcome = await api.stream('test_stream', {});
    assert.deepEqual(JSON.parse(outcome.content), { ok: true });
    assert.equal(outcome.events.at(-1).stage, 'done');
    assert.equal(f.listeners.size, 0);
    assert.equal(f.callbacks.size, 0);
    assert.equal(f.commands.filter(command => command === 'test_stream').length, 1);
    await api.close();
  } finally { f.dispose(); }
});

test('native string rejections retain the actionable message without retry', async () => {
  const f = fixture();
  try {
    const api = await connect(f.options);
    await assert.rejects(api.invoke('rejected_turn'), /当前目标没有可用交互动作/);
    assert.equal(f.commands.filter(command => command === 'rejected_turn').length, 1);
    await api.close();
  } finally { f.dispose(); }
});

test('stream error is reported without retry and still removes listeners and callbacks', async () => {
  const f = fixture();
  try {
    const api = await connect(f.options);
    await assert.rejects(api.stream('test_error', {}), error => error.message === 'fixture failure' && error.events.length === 1);
    assert.equal(f.listeners.size, 0);
    assert.equal(f.callbacks.size, 0);
    assert.equal(f.commands.filter(command => command === 'test_error').length, 1);
    await api.close();
  } finally { f.dispose(); }
});
