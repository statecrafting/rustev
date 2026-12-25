// Spec 079: `decide` returns the decision's `rustev.text-result/1` as `text`
// (parsed) and `raw.text` (its record canonical bytes). One test per row of
// section 5, with scripted host backends: a generate step and a host output
// screener. Every input is SYNTHETIC; the clock is manual.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const rustev = createRequire(import.meta.url)('../index.js');
const root = resolve(import.meta.dirname, '../../..');
const read = (p) => readFileSync(join(root, 'tools/rustev-conformance', p));
// The conformance suite's generation plan: one generate step, `item_text`,
// for a `recommend` proposal; `headline` and `why` required with
// backstops, `tags` optional without one.
const generationPlan = JSON.parse(read('fixtures/capture/capture-generation.plan.json'));
const descriptor = JSON.parse(read('fixtures/capture/capture-generation.descriptor.json'));
const snapshot = read('fixtures/capture/capture-generation.snapshot.json');
const template = { schema: 'rustev.prompt-template/1', id: 'item-text', version: '1.0.0',
  instructions: 'Describe the item.', params: [] };
const NOW = 1_790_164_800_000;
const CANARY = 'GENERATED-CANARY-079';
const charge = { observed: { units: 1 } };
const record = (fields) => ({ output: { text_record: fields }, charge, remote: 'finished' });
const valid = { headline: { text: `Hello ${CANARY}` }, why: { text: 'A useful choice' }, tags: { list: ['quiet'] } };
const json = (bytes) => JSON.parse(Buffer.from(bytes).toString('utf8'));
const isScreen = (call) => json(call.projection).task === 'rustev.screen/1';

/** The plan's definition, edited by `edit`. */
function definition(edit = () => {}) {
  const d = structuredClone(generationPlan.definition);
  edit(d, d.steps[0]?.body.generate);
  return d;
}

/** A host output screener on the same backend (spec 037 3.8, 078). */
function screened(d, g) {
  g.screen.output = { screener: { backend: { ...g.backend, binding: { backend: descriptor.backend_id } } } };
  d.limits.max_semantic_requests = 4;
}
const screenerDescriptor = {
  ...descriptor,
  operations: [...descriptor.operations, { operation: 'proposition', output: 'screen', max_options: 2,
    screen: { policy_version: 'synthetic/1', categories: ['injection'], max_text_bytes: 400, text_unit_bytes: 16 } }],
};

async function engine(t, infer, { telemetry, desc = descriptor } = {}) {
  const delivered = [];
  const e = await rustev.Engine.create({
    clock: 'manual',
    runtime: { maxInFlight: 2, maxQueued: 0, maxParallelRequests: 1, sinkTimeoutMs: 20_000 },
    sink: { queueCapacity: 8, acceptsRun3: true, deliver: async (r, { decisionId }) => { delivered.push(Buffer.from(r)); return `ack:${decisionId}`; } },
    backends: [{ descriptor: desc, costModel: 'bounded', costBound: { bounded: { max_units: 1 } },
      maxConcurrency: 8, queueCapacity: 64, infer }],
    ...(telemetry ? { telemetry } : {}),
  });
  t.after(() => e.shutdown({ drainMs: 1000 }));
  return { e, delivered };
}
async function decide(t, def, infer, options = {}) {
  const { e, delivered } = await engine(t, infer, options);
  const p = await e.compile({ definition: def, descriptors: [options.desc ?? descriptor], templates: [template] });
  const r = await p.decide({ decisionId: 'd', snapshot, evaluationTimeMs: NOW }, options.decide);
  return { r, delivered, e };
}
const item = (r) => r.text.steps[0].items[0];

test('a decision with a generate step returns its text result, parsed from raw.text', async (t) => {
  const { r } = await decide(t, definition(), async () => record(valid));
  assert.equal(r.completion, 'judged');
  assert.ok(r.raw.text instanceof Uint8Array);
  assert.deepEqual(r.text, json(r.raw.text));
  assert.equal(r.text.schema, 'rustev.text-result/1');
  assert.equal(r.text.decision_id, 'd');
  assert.equal(r.text.plan_id, r.judgment.plan_id);
  const g = item(r).generated;
  assert.deepEqual(g.headline.value, { text: `Hello ${CANARY}` });
  assert.equal(g.headline.origin, 'generated');
  assert.deepEqual(r.text.counts.generated, 3);
});

test('row 1: a plan without generate steps has null text and no other change', async (t) => {
  const d = definition((d) => { d.schema = 'rustev.definition/1'; d.steps = []; });
  const { e } = await engine(t, async () => { throw new Error('no inference'); });
  const p = await e.compile({ definition: d, descriptors: [descriptor] });
  const r = await p.decide({ decisionId: 'd', snapshot, evaluationTimeMs: NOW });
  assert.equal(r.completion, 'judged');
  assert.equal(r.text, null);
  assert.equal(r.raw.text, null);
  assert.deepEqual(Object.keys(r).sort(), ['completion', 'delivery', 'evidence', 'judgment', 'raw', 'text']);
  assert.deepEqual(Object.keys(r.raw).sort(), ['evidence', 'judgment', 'text']);
  assert.deepEqual(r.judgment, json(r.raw.judgment));
  assert.deepEqual(r.evidence, json(r.raw.evidence));
  assert.deepEqual(r.delivery, { kind: 'acknowledged', receipt: 'ack:d' });
});

test('row 2: a cancelled decision has null text', async (t) => {
  const controller = new AbortController();
  let dispatched = 0;
  const infer = (call) => new Promise((_, reject) => {
    dispatched++;
    call.signal.addEventListener('abort', () => reject(new rustev.SeamFailure({
      failureClass: 'cancelled', charge: 'unknown', remote: 'possibly_continuing', cancel: 'unconfirmed' })));
  });
  const { e } = await engine(t, infer);
  const p = await e.compile({ definition: definition(), descriptors: [descriptor], templates: [template] });
  const d = p.decide({ decisionId: 'd', snapshot, evaluationTimeMs: NOW }, { signal: controller.signal });
  const end = Date.now() + 120_000;
  while (dispatched === 0) {
    assert.ok(Date.now() < end, 'the generate request was never dispatched');
    await new Promise((r) => setImmediate(r));
  }
  controller.abort();
  const r = await d;
  assert.equal(r.completion, 'cancelled');
  assert.equal(r.judgment, null);
  assert.equal(r.text, null);
  assert.equal(r.raw.text, null);
});

test('row 3: a generate step whose when does not match is skipped, and text is present', async (t) => {
  // `recommend` is proposed only under a condition that never holds.
  const d = definition((d) => {
    const never = structuredClone(d.policy.rules[0]);
    Object.assign(never, { id: 'never', when: { not: 'always' } });
    d.policy.rules[0].then.propose.action = 'escalate';
    d.policy.rules.unshift(never);
  });
  const { r } = await decide(t, d, async () => { throw new Error('no inference'); });
  assert.notEqual(r.text, null);
  assert.deepEqual(r.text.steps[0].state, { skipped: { reason: 'outcome_not_matched' } });
  assert.deepEqual(r.text.steps[0].items, []);
  assert.deepEqual(r.text, json(r.raw.text));
});

test('row 4: an invalid backend output takes the backstop with invalid_output', async (t) => {
  // A single-line field answered with two lines, in the first round and in
  // the repair round.
  const { r } = await decide(t, definition(), async () => record({ ...valid, headline: { text: 'two\nlines' } }));
  const h = item(r).generated.headline;
  assert.deepEqual(h.origin, { backstop: { reason: 'invalid_output' } });
  assert.deepEqual(h.value, { text: 'An option' });
  assert.equal(item(r).generated.why.origin, 'generated');
});

test('row 5: a field blocked by a host output screener takes the backstop with screen_blocked', async (t) => {
  const infer = async (call) => isScreen(call)
    ? { output: { screen: { blocked: true, categories: [], units: 'not_reported' } }, charge, remote: 'finished' }
    : record(valid);
  const { r } = await decide(t, definition(screened), infer, { desc: screenerDescriptor });
  for (const field of ['headline', 'why']) {
    assert.deepEqual(item(r).generated[field].origin, { backstop: { reason: 'screen_blocked' } }, field);
  }
  assert.equal(r.text.counts.reasons.screen_blocked >= 2, true);
  assert.ok(!Buffer.from(r.raw.text).toString().includes(CANARY));
});

test('row 6: an optional field without a backstop that failed is absent, with no value', async (t) => {
  const { r } = await decide(t, definition(), async () => record({ ...valid, tags: { list: ['not-in-vocabulary'] } }));
  const tags = item(r).generated.tags;
  assert.deepEqual(tags.origin, { absent: { reason: 'invalid_output' } });
  assert.equal(Object.hasOwn(tags, 'value'), false);
  assert.equal(r.text.counts.absent, 1);
});

test('row 7: raw.text is the Rust runtime\'s bytes for the same inputs', async (t) => {
  // The conformance case `runtime.text-result` pins the Rust runtime's
  // record canonical bytes for this plan, request, answer and clock.
  const c = JSON.parse(read('cases/runtime/runtime.text-result.json'));
  const answer = c.runtime.backends[0].answers['*'][0].output;
  const { e } = await engine(t, async () => ({ ...answer, remote: 'finished' }));
  const p = await e.compile({ plan: read(c.inputs.find((i) => i.name === c.runtime.plan).path.replace('tools/rustev-conformance/', '')), descriptors: [descriptor] });
  const r = await p.decide({ decisionId: c.runtime.requests[0].decision_id, snapshot, evaluationTimeMs: c.runtime.requests[0].evaluation_time_ms });
  const golden = read(c.outputs.find((o) => o.file.endsWith('.text.json')).golden.replace('tools/rustev-conformance/', ''));
  assert.deepEqual(Buffer.concat([Buffer.from(r.raw.text), Buffer.from('\n')]), golden);
  assert.deepEqual(r.text, JSON.parse(golden));
});

test('row 8: the sink\'s record carries no generated text', async (t) => {
  // R-1: the text reaches only the decide result. The telemetry half is the
  // next test (spec 080, 3.6).
  const { r, delivered, e } = await decide(t, definition(), async () => record(valid));
  assert.ok(Buffer.from(r.raw.text).toString().includes(CANARY));
  assert.equal(delivered.length, 1);
  assert.deepEqual(delivered[0], Buffer.from(r.raw.evidence));
  assert.ok(!delivered[0].toString().includes(CANARY));
  assert.ok(!Buffer.from(r.raw.judgment).toString().includes(CANARY));
  assert.ok(!JSON.stringify(e.gauges()).includes(CANARY));
});

test('row 8, telemetry (080 3.6): a generate step span is exported, with no generated text or digest', async (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'rustev-node-generation-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, 'trace.jsonl');
  const telemetry = { exporter: { kind: 'jsonl', path }, acknowledgement: 'exported', requireTelemetry: true,
    key: { bytes: new Uint8Array(32).fill(7), keyId: 'test' } };
  const infer = async () => record({ ...valid, why: { text: 'Second CANARY-080 value' }, tags: { list: ['not-in-vocabulary'] } });
  const { r, delivered } = await decide(t, definition(), infer, { telemetry });
  const bare = await decide(t, definition(), infer);
  // Telemetry changes neither the record nor the text.
  assert.deepEqual(delivered, bare.delivered);
  assert.deepEqual(r.raw.text, bare.r.raw.text);

  const exported = readFileSync(path, 'utf8');
  const lines = exported.trim().split('\n').map(JSON.parse);
  const steps = lines.filter((l) => l.name === 'rustev.step');
  assert.equal(steps.length, 1);
  assert.equal(steps[0].attributes['rustev.step.kind'].v, 'generate');
  assert.equal(steps[0].attributes['rustev.generation.count.generated'].v, 2);
  const fields = steps[0].events.filter((e) => e.name === 'rustev.text.field');
  assert.deepEqual(fields.map((e) => [e.attributes.field.v, e.attributes.origin.v]),
    [['headline', 'generated'], ['tags', 'absent'], ['why', 'generated']]);
  assert.equal(lines[0].attributes['rustev.text_origin'].v, r.text.text_origin);

  const generated = Object.values(item(r).generated).filter((f) => f.value).map((f) => f.value.text);
  assert.equal(generated.length, 2);
  for (const value of generated) assert.ok(!exported.includes(value), value);
  const digests = r.evidence.core.recorded.generation
    .flatMap((g) => g.items).flatMap((i) => Object.values(i.generated)).flatMap((f) => f.value_digest ?? []);
  assert.equal(digests.length, 2);
  for (const d of digests) assert.ok(!exported.includes(d.replace('sha256:', '')), d);
});

test('081 3.10: a plan that screens an input keeps its required telemetry, with no screened text', async (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'rustev-node-screening-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, 'trace.jsonl');
  const telemetry = { exporter: { kind: 'jsonl', path }, acknowledgement: 'exported', requireTelemetry: true,
    key: { bytes: new Uint8Array(32).fill(7), keyId: 'test' } };
  const core = (p) => JSON.parse(readFileSync(join(root, 'crates/rustev-core/tests/golden', p)));
  const desc = { ...descriptor, backend_id: 'screen', operations: [{ operation: 'proposition', output: 'screen', max_options: 2,
    screen: { policy_version: 'synthetic/1', categories: ['injection'], max_text_bytes: 48, text_unit_bytes: 16 } }] };
  const text = 'CANARY-081 input';
  const value = (field, provenance, v) => ({ field, value: v, provenance, as_of_ms: NOW, source: 'synthetic' });
  const screenedSnapshot = { ...JSON.parse(snapshot), entries: [
    value('request', 'user-supplied', { text, behaviour_text: 'calm' }),
    value('candidates', 'third-party', [{ id: 'a', description: `${text} blocked` }, { id: 'b', description: text }]),
  ] };
  const infer = async (call) => ({ charge, remote: 'finished', output: { screen: {
    blocked: Buffer.from(call.projection).includes('blocked'), categories: [], units: 'not_reported' } } });
  const run = async (options) => {
    const { e, delivered } = await engine(t, infer, { ...options, desc });
    const p = await e.compile({ definition: core('screening.definition.json'), descriptors: [desc] });
    const r = await p.decide({ decisionId: 'd', snapshot: screenedSnapshot, evaluationTimeMs: NOW });
    return { r, delivered, stats: e.gauges().telemetry };
  };
  const { r, delivered, stats } = await run({ telemetry });
  assert.equal(r.completion, 'judged');
  assert.equal(r.delivery.kind, 'acknowledged');
  assert.deepEqual(delivered, (await run()).delivered);
  assert.deepEqual(stats.spans.lost, {});

  const exported = readFileSync(path, 'utf8');
  const steps = exported.trim().split('\n').map(JSON.parse).filter((l) => l.name === 'rustev.step');
  const kinds = steps.map((l) => [l.attributes['rustev.step.id'].v, l.attributes['rustev.step.kind'].v]);
  assert.deepEqual(kinds, [['screen:caller_text:0', 'screen'], ['screen:behaviour:0', 'screen'],
    ['screen:catalogue:0:items', 'exact'], ['screen:catalogue:0', 'screen']]);
  const list = steps[3];
  assert.equal(list.attributes['rustev.screening.count.blocked'].v, 1);
  assert.equal(list.attributes['rustev.screening.count.pass'].v, 1);
  assert.deepEqual(list.events.filter((e) => e.name === 'rustev.screening.result').map((e) => e.attributes.verdict.v),
    ['blocked', 'pass']);
  assert.ok(!exported.includes('CANARY-081'));
  const digests = r.evidence.core.recorded.screening.map((e) => e.text_digest.replace('sha256:', ''));
  assert.equal(digests.length, 4);
  for (const d of digests) assert.ok(!exported.includes(d), d);
});
