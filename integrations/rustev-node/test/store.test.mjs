// Spec 063 increment 4 (3.4, 3.6, 3.7): the store seam, plan.invalidate,
// the host-seam cases of 3.13.3 for the store, and the reference
// Valkey-shaped double with its non-atomic variants. SYNTHETIC content, a
// manual clock, no network access and no wall-clock sleep.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { collect } from './gc.mjs';
import { ValkeyCluster, ValkeyStore } from './valkey-double.mjs';
const rustev = createRequire(import.meta.url)('../index.js');
const fx = (dir, n) => readFileSync(new URL(`../../../tools/rustev-conformance/fixtures/${dir}/${n}`, import.meta.url));
const NOW = 1790164800000;

const term = (t) => `SYNTHETIC ${t} term`;
const contract = {
  schema: term('schema'), namespace: term('namespace'), durability: term('durability'),
  encryption: term('encryption'), atomicity: term('atomicity'), conflict: 'first writer wins',
  expiry: term('expiry'), invalidation: term('invalidation'), erasure: term('erasure'),
};
const outputs = {
  'support.topic': { logits: { billing: 4, integration_defect: 0, account_access: 0, other: 0 } },
  'support.frustration': { logits: { calm: 3, frustrated: 0, very_angry: 0 } },
  'support.deadline': { logits: { false: 3, true: 0 } },
};
const descriptors = ['synthetic-linear-head', 'synthetic-label-only', 'synthetic-linear-head-replica', 'synthetic-other-head']
  .map((n) => fx('runtime', `${n}.descriptor.json`));
// A Promise that never settles and that the host drops at once: nothing here
// keeps it reachable, so the binding must (3.4.5).
const never = () => new Promise(() => {});
const tick = () => new Promise((r) => setImmediate(r));
// The engine answers on its own threads, so a wait is bounded by wall time and
// not by event loop turns, which pass in a few milliseconds while a loaded
// runner has not yet run those threads (as in negative.test.mjs).
const UNTIL_MS = 120_000;
async function until(what, cond) {
  const start = Date.now();
  while (Date.now() - start < UNTIL_MS) { if (cond()) return; await tick(); }
  if (cond()) return;
  throw new Error(`waited ${UNTIL_MS} ms for ${what}`);
}

/** An engine over `store` with a backend answering every task; `calls`
 * counts the backend's dispatches across engines sharing it. */
async function engine(t, store, { plan = 'store.plan.json', calls = { backend: 0 }, maxInFlight = 1, shutdown = true } = {}) {
  const e = await rustev.Engine.create({
    clock: 'manual', runtime: { maxInFlight, maxQueued: 0, maxParallelRequests: 3, sinkTimeoutMs: 20000 },
    sink: { queueCapacity: 8, deliver: async () => 'ack' },
    backends: [{ descriptor: fx('runtime', 'synthetic-linear-head.descriptor.json'), costModel: 'bounded',
      costBound: { bounded: { max_units: 5 } }, maxConcurrency: 3, queueCapacity: 8,
      infer: async (call) => { calls.backend++; return { output: outputs[JSON.parse(Buffer.from(call.projection)).task], charge: { observed: { units: 1 } } }; } }],
    ...(store ? { store } : {}),
  });
  // A test that shuts the engine down itself opts out of the cleanup one.
  if (shutdown) t.after(() => e.shutdown({ drainMs: 1000 }));
  const dir = plan.startsWith('support') ? 'runtime' : 'store';
  const p = await e.compile({ plan: fx(dir, plan), descriptors, calibrations: [fx('runtime', 'topic.calibration.json')] });
  return { e, p, calls };
}
const decide = (p, id, at = NOW, opts = {}) =>
  p.decide({ decisionId: id, snapshot: fx('runtime', 'support.snapshot.json'), evaluationTimeMs: at }, opts);
const outcomes = (r) => r.evidence.requests.map((q) => q.optimization.outcome);
const every = (r, o) => outcomes(r).length === 3 && outcomes(r).every((x) => x === o);
const diagnosed = (r, needle) => r.evidence.requests.every((q) => q.optimization.diagnostics.some((d) => d.includes(needle)));
const gauge = (e) => e.gauges().seams.find((s) => s.name === 'store');

/** A store whose methods are given, the rest of an atomic double behind. */
function scripted(over = {}) {
  const inner = new ValkeyStore(new ValkeyCluster(), contract);
  const st = { contract, queueCapacity: 8, calls: inner.calls };
  for (const m of ['get', 'put', 'delete', 'invalidate']) st[m] = over[m] ?? ((c) => inner[m](c));
  if (over.queueCapacity) st.queueCapacity = over.queueCapacity;
  return st;
}

test('the store contract is checked before any thread; prepare keeps store_missing and store_contract_mismatch', async (t) => {
  const base = { clock: 'manual', runtime: { maxInFlight: 1, maxQueued: 0, maxParallelRequests: 1, sinkTimeoutMs: 1000 },
    sink: { queueCapacity: 1, deliver: async () => 'ack' } };
  const { erasure, ...noErasure } = contract;
  for (const c of [noErasure, { ...contract, erasure: '' }, { ...contract, extra: 'x' }, null]) {
    await assert.rejects(rustev.Engine.create({ ...base, store: { ...scripted(), contract: c } }),
      (err) => err instanceof rustev.ConfigRefused && err.code === 'invalid_store_contract', JSON.stringify(c));
  }
  for (const queueCapacity of [0, undefined, null, '4', NaN, 1.5, -1, 65_537, 2 ** 32 + 1]) {
    await assert.rejects(rustev.Engine.create({ ...base, store: { ...scripted(), queueCapacity } }),
      (err) => err instanceof rustev.ConfigRefused && err.code === 'out_of_range'
        && err.detail.field === 'store.queueCapacity' && err.detail.min === 1 && err.detail.max === 65_536,
      String(queueCapacity));
  }
  await assert.rejects(engine(t, undefined), (err) => err instanceof rustev.PlanPrepareRefused && err.code === 'store_missing');
  await assert.rejects(engine(t, { ...scripted(), contract: { ...contract, conflict: 'last writer wins' } }),
    (err) => err instanceof rustev.PlanPrepareRefused && err.code === 'store_contract_mismatch');
});

test('a restarted engine hits the same Valkey store; an advanced generation misses', async (t) => {
  const cluster = new ValkeyCluster();
  // Entries stay on invalidation (G2 makes removal optional), so the
  // advanced generation is what turns them into misses.
  const store = new ValkeyStore(cluster, contract, { removeOnInvalidate: false });
  const calls = { backend: 0 };
  const cold = await decide((await engine(t, store, { calls })).p, 'cold');
  assert.ok(every(cold, 'miss'), outcomes(cold));
  assert.equal(calls.backend, 3);
  assert.equal(store.calls.put, 3);
  const warm = await decide((await engine(t, store, { calls })).p, 'warm', NOW + 1000);
  assert.ok(every(warm, 'hit'), outcomes(warm));
  assert.equal(calls.backend, 3);
  assert.equal(store.calls.put, 3, 'hits write nothing');
  assert.deepEqual(warm.judgment.outcome, cold.judgment.outcome);
  for (const q of warm.evidence.requests) assert.equal(q.optimization.age_ms, 1000);
  // Another process's invalidation, through a third engine.
  const third = await engine(t, store, { calls });
  const inv = await third.p.invalidate();
  assert.deepEqual(inv.persistent, { generation: 1, removed: 0 });
  assert.equal(inv.complete, true);
  const after = await decide((await engine(t, store, { calls })).p, 'after', NOW + 2000);
  assert.ok(every(after, 'miss') && diagnosed(after, 'generation_advanced'), outcomes(after));
  assert.equal(calls.backend, 6);
});

test('store failures follow the plan policy and are never hits', async (t) => {
  const failing = () => scripted({ get: async () => { throw new Error('SYNTHETIC get failure'); } });
  {
    const { p, calls } = await engine(t, failing(), { plan: 'store-closed.plan.json' });
    const r = await decide(p, 'closed');
    assert.ok(every(r, 'refused') && diagnosed(r, 'store_failed'), outcomes(r));
    assert.equal(calls.backend, 0);
  }
  {
    const st = failing();
    const r = await decide((await engine(t, st)).p, 'open');
    assert.ok(every(r, 'miss') && diagnosed(r, 'store_failed'), outcomes(r));
    assert.equal(st.calls.put, 0, 'a failed read captured no generations');
  }
  const oversized = async () => ({ bytes: new Uint8Array(4 * 1024 * 1024 + 1), generations: { namespace: 0, scope: 0 } });
  // More than 4 MiB is a failure, not a corrupt entry: a fail-closed plan
  // refuses instead of dispatching.
  {
    const { p, calls } = await engine(t, scripted({ get: oversized }), { plan: 'store-closed.plan.json' });
    const r = await decide(p, 'oversized');
    assert.ok(every(r, 'refused') && diagnosed(r, 'store_failed'), outcomes(r));
    assert.equal(calls.backend, 0);
  }
  // Out of bounds: generation 2^53, a fractional generation, an unknown
  // put answer, bytes that are not a Uint8Array.
  for (const [over, needle] of [
    [{ get: async () => ({ bytes: null, generations: { namespace: 2 ** 53, scope: 0 } }) }, 'not a safe integer'],
    [{ get: async () => ({ bytes: null, generations: { namespace: 0.5, scope: 0 } }) }, 'not a safe integer'],
    [{ put: async () => 'maybe' }, 'store_failed'],
    [{ get: async () => ({ bytes: 'not bytes', generations: { namespace: 0, scope: 0 } }) }, 'store_failed'],
    [{ get: oversized }, 'exceeds 4 MiB'],
  ]) {
    const r = await decide((await engine(t, scripted(over))).p, 'bounds');
    assert.ok(every(r, 'miss') && diagnosed(r, needle), JSON.stringify(r.evidence.requests.map((q) => q.optimization.diagnostics)));
  }
});

test('a full store queue is a store failure at once; a late get is discarded and counted', async (t) => {
  let release;
  const held = new Promise((r) => { release = r; });
  const signals = [];
  const st = scripted({ queueCapacity: 1, get: async (c) => { signals.push(c.signal); await held; return { bytes: null, generations: { namespace: 0, scope: 0 } }; } });
  const { e, p } = await engine(t, st, { maxInFlight: 2 });
  const first = decide(p, 'first');
  await until('the held get', () => gauge(e).queueDepth === 1);
  const second = await decide(p, 'second');
  assert.ok(diagnosed(second, 'host_seam_queue_full'), JSON.stringify(second.evidence.requests.map((q) => q.optimization.diagnostics)));
  assert.ok(gauge(e).refusedFull >= 1);
  // The first decision's deadline passes on the manual clock with its get
  // unsettled: a store failure, then a late settlement.
  await until('the deadline timer', () => e.clockDelays().length > 0);
  e.advanceClock(Math.max(...e.clockDelays()));
  const r = await first;
  assert.ok(diagnosed(r, 'store_failed'), JSON.stringify(r.evidence.requests.map((q) => q.optimization.diagnostics)));
  assert.ok(gauge(e).abandonedPending >= 1);
  await until('the abort at the deadline (3.4.3)', () => signals.length > 0 && signals.every((x) => x.aborted));
  release();
  await until('the late discard', () => gauge(e).lateResolutionsDiscarded >= 1 && gauge(e).abandonedPending === 0);
});

test('plan.invalidate reaches the store; a never-settling store call ends at timeoutMs as pending', async (t) => {
  let signal;
  const st = scripted({ invalidate: (c) => { signal = c.signal; return never(); } });
  const { e, p } = await engine(t, st);
  await decide(p, 'cold');
  const gets = st.calls.get;
  const pending = p.invalidate({ timeoutMs: 50 });
  await until('the timeout timer', () => e.clockDelays().includes(50));
  e.advanceClock(50);
  const r = await pending;
  assert.equal(r.persistent, 'pending');
  assert.equal(r.complete, false);
  assert.ok(signal.aborted, 'the store call is aborted at the timeout');
  assert.equal(gauge(e).abandonedPending, 1);
  // Unavailable: no persistent read or write for the selection.
  const d = await decide(p, 'unavailable');
  assert.ok(every(d, 'miss') && diagnosed(d, 'unavailable until invalidation completes'), outcomes(d));
  assert.equal(st.calls.get, gets);
  // Bounds, and a plan without an optimization namespace.
  await assert.rejects(p.invalidate({ timeoutMs: 0 }), (err) => err instanceof rustev.ConfigRefused && err.code === 'out_of_range');
  await assert.rejects(p.invalidate({ timeoutMs: 600_001 }), (err) => err instanceof rustev.ConfigRefused);
  const plain = await engine(t, scripted(), { plan: 'support.plan.json' });
  assert.equal(await plain.p.invalidate(), null);
});

test('a dropped store Promise is collected neither while the runtime waits nor after it stopped', async (t) => {
  const { e, p } = await engine(t, scripted({ invalidate: never }));
  let settled = false;
  const pending = p.invalidate({ timeoutMs: 50 }).finally(() => { settled = true; });
  await until('the timeout timer', () => e.clockDelays().includes(50));
  await until('the call', () => gauge(e).queueDepth === 1);
  await collect();
  assert.equal(settled, false, 'the call does not end before its timeout');
  assert.equal(gauge(e).queueDepth, 1, 'the runtime still waits');
  e.advanceClock(50);
  assert.equal((await pending).persistent, 'pending');
  await collect();
  const g = gauge(e);
  assert.deepEqual([g.abandonedPending, g.lateResolutionsDiscarded], [1, 0]);
});

test('a store invalidation that throws leaves the selection pending; a later call completes it', async (t) => {
  let fail = true;
  const inner = new ValkeyStore(new ValkeyCluster(), contract);
  const st = scripted({ invalidate: async (c) => { if (fail) throw new Error('SYNTHETIC invalidate failure'); return inner.invalidate(c); },
    get: (c) => inner.get(c), put: (c) => inner.put(c), delete: (c) => inner.delete(c) });
  const { p } = await engine(t, st);
  await decide(p, 'cold');
  const failed = await p.invalidate();
  assert.deepEqual([failed.persistent, failed.complete], ['pending', false]);
  fail = false;
  const done = await p.invalidate();
  assert.deepEqual([done.persistent, done.complete], [{ generation: 1, removed: 3 }, true]);
  const after = await decide(p, 'after');
  assert.ok(every(after, 'miss'), outcomes(after));
  const warm = await decide(p, 'warm');
  assert.ok(every(warm, 'hit'), outcomes(warm));
});

test('a store call made for a decision carries its remaining time and its terms; an invalidation carries none', async (t) => {
  const inner = new ValkeyStore(new ValkeyCluster(), contract);
  const seen = { get: [], put: [], invalidate: [] };
  const recorded = (m) => (c) => { seen[m].push(c); return inner[m](c); };
  const { p } = await engine(t, scripted({ get: recorded('get'), put: recorded('put'), invalidate: recorded('invalidate') }));
  await decide(p, 'cold');
  await p.invalidate();
  assert.deepEqual([seen.get.length, seen.put.length, seen.invalidate.length], [3, 3, 1]);
  // 3.4.3: until the decision's deadline (2,000 ms, no time has passed),
  // absent for a call made for no decision.
  for (const c of [...seen.get, ...seen.put]) assert.equal(c.remainingMs, 2000);
  assert.equal(seen.invalidate[0].remainingMs, undefined);
  // 3.6.2: the plan's budgets, and expiry as an evaluation time.
  for (const { terms } of seen.put) {
    assert.deepEqual([terms.maxScopeBytes, terms.maxNamespaceBytes, terms.expiresMs], [1_000_000, 10_000_000, NOW + 60_000]);
  }
});

test('a store call made for a decision carries its traceparent; other calls and the record carry none', async (t) => {
  const inner = new ValkeyStore(new ValkeyCluster(), contract);
  const seen = [];
  const over = {};
  for (const m of ['get', 'put', 'invalidate']) over[m] = (c) => { seen.push([m, c.traceparent]); return inner[m](c); };
  const { p } = await engine(t, scripted(over), { maxInFlight: 2 });
  const trace = (n) => `00-4bf92f3577b34da6a3ce929d0e0e473${n}-00f067aa0ba902b7-01`;
  const r = await decide(p, 'traced', NOW, { traceparent: trace(6) });
  assert.deepEqual(seen.map(([m]) => m).sort(), ['get', 'get', 'get', 'put', 'put', 'put']);
  assert.ok(seen.every(([, tp]) => tp === trace(6)), JSON.stringify(seen));
  assert.ok(!Buffer.from(r.raw.evidence).toString().includes(trace(6)));
  // Two at once: each decision's calls carry its own.
  seen.length = 0;
  await Promise.all([7, 8].map((n) => decide(p, `traced/${n}`, NOW, { traceparent: trace(n) })));
  for (const n of [7, 8]) assert.equal(seen.filter(([m, tp]) => m === 'get' && tp === trace(n)).length, 3, JSON.stringify(seen));
  seen.length = 0;
  await decide(p, 'untraced');
  await p.invalidate();
  assert.equal(seen.length, 4);
  assert.ok(seen.every(([, tp]) => tp === undefined), JSON.stringify(seen));
});

test('every put answer keeps its name in the record', async (t) => {
  for (const answer of ['generation_advanced', 'over_budget', 'conflict']) {
    const r = await decide((await engine(t, scripted({ put: async () => answer }))).p, 'answered');
    const seen = JSON.stringify(r.evidence.requests.map((q) => q.optimization.diagnostics));
    assert.ok(every(r, 'miss') && diagnosed(r, answer), `${answer}: ${seen}`);
  }
});

test('invalidating one principal selects that scope alone', async (t) => {
  const inner = new ValkeyStore(new ValkeyCluster(), contract);
  const scopes = {};
  const selectors = [];
  let who;
  const { p } = await engine(t, scripted({
    get: (c) => { (scopes[who] ??= new Set()).add(c.scope); return inner.get(c); },
    put: (c) => inner.put(c),
    invalidate: (c) => { selectors.push(c.selector); return inner.invalidate(c); },
  }));
  const as = (tenant, id) => { who = tenant; return decide(p, id, NOW, { principalHandle: Buffer.from(tenant) }); };
  await as('tenant-a', 'a/1');
  await as('tenant-b', 'b/1');
  assert.deepEqual([scopes['tenant-a'].size, scopes['tenant-b'].size], [1, 1]);
  const inv = await p.invalidate({ principalHandle: Buffer.from('tenant-a') });
  assert.deepEqual(selectors, [{ scope: [...scopes['tenant-a']][0] }]);
  assert.deepEqual([inv.persistent, inv.complete], [{ generation: 1, removed: 3 }, true]);
  const b = await as('tenant-b', 'b/2');
  assert.ok(every(b, 'hit'), outcomes(b));
  const a = await as('tenant-a', 'a/2');
  assert.ok(every(a, 'miss'), outcomes(a));
  await p.invalidate();
  assert.equal(selectors[1], 'namespace');
});

test('an invalidate answer out of bounds is a failure, never a completed invalidation', async (t) => {
  for (const answer of [undefined, {}, { generation: 1 }, { generation: 2 ** 53, removed: 0 }, { generation: 0.5, removed: 0 }, { generation: 1, removed: -1 }]) {
    const { p } = await engine(t, scripted({ invalidate: async () => answer }));
    const r = await p.invalidate();
    assert.deepEqual([r.persistent, r.complete], ['pending', false], JSON.stringify(answer));
  }
});

test('timeoutMs defaults to 30,000', async (t) => {
  const { e, p } = await engine(t, scripted({ invalidate: never }));
  const pending = p.invalidate();
  await until('the default timer', () => e.clockDelays().length > 0);
  const delays = e.clockDelays();
  // Settled before the assertion, so a failure does not hold the process.
  e.advanceClock(Math.max(...delays));
  assert.equal((await pending).persistent, 'pending');
  assert.deepEqual(delays, [30_000]);
});

test('a plan with a memory tier alone reports what it removed and no persistent tier', async (t) => {
  const { e } = await engine(t, undefined, { plan: 'support.plan.json' });
  const source = JSON.parse(fx('store', 'store.plan.json'));
  const policy = source.execution.declared.policy;
  delete policy.optimization.persistent_cache;
  policy.optimization.memory_cache = { ttl_ms: 60000, max_entries: 100, max_bytes: 1000000, max_entry_bytes: 16384, max_scope_bytes: 1000000, eviction: 'fifo' };
  const p = await e.compile({ definition: source.definition, execution: policy, descriptors, calibrations: [fx('runtime', 'topic.calibration.json')] });
  await decide(p, 'cold');
  const r = await p.invalidate();
  assert.equal(r.removedEntries, 3);
  assert.ok(Number.isSafeInteger(r.removedBytes) && r.removedBytes > 0, String(r.removedBytes));
  assert.deepEqual([r.persistent, r.complete], [null, true]);
});

test('shutdown reports a pending store callback abandoned', async (t) => {
  const signals = [];
  const st = scripted({ get: (c) => { signals.push(c.signal); return never(); } });
  const { e, p } = await engine(t, st, { shutdown: false });
  const r = decide(p, 'stuck').catch((err) => err);
  // One get per request, in parallel.
  await until('the gets', () => gauge(e).queueDepth === 3);
  const s = await e.shutdown({ drainMs: 0 });
  assert.equal(s.cancelled, 1);
  assert.equal(s.abandonedPending, 3);
  assert.equal(gauge(e).queueDepth, 0, 'no slot held');
  await until('the aborts (3.4.4)', () => signals.every((x) => x.aborted));
  await r;
});

// ---- the Valkey 8.1 double: volatile-lru, primary-only reads (3.7) --------

test('volatile-lru evicts only entries; generation keys survive, so an invalidated entry is never served', async (t) => {
  // Room for the generation and counter keys and a few entries.
  const cluster = new ValkeyCluster({ maxmemory: 2_600 });
  const store = new ValkeyStore(cluster, contract);
  const calls = { backend: 0 };
  const { p } = await engine(t, store, { calls });
  await decide(p, 'cold');
  assert.ok(await p.invalidate());
  // Memory pressure: entries carry a TTL and go first; keys without one
  // (generations, byte counters) are never evicted.
  for (let i = 0; i < 20; i++) {
    cluster.primary.hset(`junk:${i}`, { v: 'x'.repeat(200) });
    cluster.primary.pexpire(`junk:${i}`, 1_000_000);
  }
  assert.ok(cluster.primary.evicted.length > 0);
  assert.ok(cluster.primary.evicted.every((k) => !/:g(:|$)/.test(k) && !/:b(:|$)/.test(k)), cluster.primary.evicted.join());
  const r = await decide(p, 'after');
  assert.ok(every(r, 'miss'), outcomes(r));
  assert.equal(calls.backend, 6);
  // With nothing evictable a write is refused with OOM and changes nothing.
  const full = new ValkeyCluster({ maxmemory: 40 });
  full.primary.set('{rx:n}:g', '1');
  assert.throws(() => full.primary.set('{rx:n}:b', '1'.repeat(64)), /OOM/);
  assert.deepEqual([...full.primary.keys.keys()], ['{rx:n}:g']);
  // A script that fails part-way leaves nothing behind: room for one more
  // small key (25 bytes each), so the first write lands and the second is
  // refused.
  const room = new ValkeyCluster({ maxmemory: 60 });
  room.primary.set('{rx:n}:g', '1');
  assert.throws(() => room.eval(room.primary, (n) => {
    n.set('{rx:n}:x', '1');
    assert.ok(n.exists('{rx:n}:x'), 'the first write landed');
    n.set('{rx:n}:b', '1'.repeat(64));
  }), /OOM/);
  assert.deepEqual([...room.primary.keys.keys()], ['{rx:n}:g']);
});

test('non-conforming variants: allkeys-lru and a reader endpoint serve stale hits Rustev cannot detect; split reads only miss', async (t) => {
  // allkeys-lru may evict a generation key: G1 broken, the invalidated
  // entry passes every check again.
  {
    // Entries remain after the advance (removal is optional).
    const cluster = new ValkeyCluster({ policy: 'allkeys-lru' });
    const store = new ValkeyStore(cluster, contract, { removeOnInvalidate: false });
    const { p } = await engine(t, store);
    await decide(p, 'cold');
    await p.invalidate();
    const gkeys = [...cluster.primary.keys.keys()].filter((k) => /:g$/.test(k));
    assert.equal(gkeys.length, 1);
    cluster.primary.del(gkeys[0]); // the eviction allkeys-lru may make
    const r = await decide((await engine(t, store)).p, 'stale');
    assert.ok(every(r, 'hit'), 'not detectable by Rustev; G1 forbids it');
  }
  // A lagging reader endpoint: G2 broken.
  {
    const cluster = new ValkeyCluster();
    const store = new ValkeyStore(cluster, contract, { readFrom: 'replica' });
    const writer = await engine(t, new ValkeyStore(cluster, contract, { removeOnInvalidate: false }));
    await decide(writer.p, 'cold');
    cluster.replicate();
    await writer.p.invalidate();
    const r = await decide((await engine(t, store)).p, 'stale');
    assert.ok(every(r, 'hit'), 'not detectable by Rustev; G2 forbids it');
    // The same read on the primary misses.
    const primary = await decide((await engine(t, new ValkeyStore(cluster, contract))).p, 'primary');
    assert.ok(every(primary, 'miss') && diagnosed(primary, 'generation_advanced'), outcomes(primary));
  }
  // Split reads (G3 broken) with an invalidation in the gap: spurious
  // misses with generation_advanced, never a stale hit.
  {
    const cluster = new ValkeyCluster();
    const writer = await engine(t, new ValkeyStore(cluster, contract, { removeOnInvalidate: false }));
    await decide(writer.p, 'cold');
    let once = true;
    const split = new ValkeyStore(cluster, contract, { atomicGet: false,
      between: async () => { if (once) { once = false; cluster.primary.incrby('{rx:x}:unused', 1); } } });
    const r = await decide((await engine(t, split)).p, 'split');
    assert.ok(every(r, 'hit'), 'with nothing in the gap a split read still hits');
    await writer.p.invalidate();
    const after = await decide((await engine(t, split)).p, 'after');
    assert.ok(!outcomes(after).includes('hit'), outcomes(after));
  }
  // Check-then-write (G4 broken) with an invalidation in the gap: the
  // entry keeps its old generations and is never served.
  {
    const cluster = new ValkeyCluster();
    let invalidator;
    const racy = new ValkeyStore(cluster, contract, { atomicPut: false,
      between: async () => { if (invalidator) { const i = invalidator; invalidator = null; await i(); } } });
    const { p } = await engine(t, racy);
    invalidator = () => p.invalidate();
    const cold = await decide(p, 'cold');
    assert.ok(every(cold, 'miss'), outcomes(cold));
    const next = await decide((await engine(t, new ValkeyStore(cluster, contract))).p, 'next');
    assert.ok(!outcomes(next).includes('hit'), outcomes(next));
    // The entry written in the gap carries the old generations: read, and
    // refused by the generation check.
    assert.ok(next.evidence.requests.some((q) => q.optimization.diagnostics.includes('generation_advanced')),
      JSON.stringify(next.evidence.requests.map((q) => q.optimization.diagnostics)));
  }
});
