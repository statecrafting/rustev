'use strict';
// Rustev's Node-API package (spec 027, 3.3 to 3.9): the TypeScript API over
// the native addon. The addon is loaded from the platform package that
// matches this process (3.13.2); nothing is downloaded at install or load
// time, and a missing platform package is a typed error naming it.

const { existsSync } = require('node:fs');
const { join } = require('node:path');

// ---- errors (3.4) -------------------------------------------------------

class RustevError extends Error {
  constructor(code, detail, message) {
    super(message ?? `${code}${detail === undefined || detail === null ? '' : `: ${JSON.stringify(detail)}`}`);
    this.name = new.target.name;
    this.code = code;
    this.detail = detail;
  }
}
const classes = {};
for (const name of [
  'CompileRefusal',
  'InvalidDocument',
  'InvalidInput',
  'ConfigRefused',
  'PlanPrepareRefused',
  'AdmissionRejected',
  'DeadlineExceeded',
  'CancelledBeforeAdmission',
  'SinkFailure',
  'GenerationFailed',
  'CaptureConfigRefused',
  'ContextUnavailable',
  'InvalidTraceContext',
  'EngineShutDown',
  'BudgetExhausted',
  'InternalError',
  'PlatformPackageMissing',
]) {
  classes[name] = { [name]: class extends RustevError {} }[name];
}

/** A host seam's typed failure (3.6.5): its class, the charge it observed
 * and the remote end it knows. */
class SeamFailure extends Error {
  /** `failureClass` is `transient`, `overloaded`, `permanent`, `denied`
   * (an acquisition source only, spec 063 3.5.5; never retried) or, answering
   * a cancellation, `cancelled` with `cancel` `stopped` (the default) or
   * `unconfirmed`. */
  constructor({ failureClass, charge, remote, cancel, detail = '' }) {
    super(detail || failureClass);
    this.name = 'SeamFailure';
    this.failureClass = failureClass;
    this.charge = charge;
    this.remote = remote;
    this.cancel = cancel;
  }
}

/** The typed error a native failure stands for. */
function typed(e) {
  // Already typed (thrown by this layer): unchanged.
  if (!(e instanceof Error) || e instanceof RustevError) return e;
  let parsed;
  try {
    parsed = JSON.parse(e.message);
  } catch {
    return new classes.InternalError('internal', e.message);
  }
  const C = classes[parsed.class] ?? classes.InternalError;
  const err = new C(parsed.code, parsed.detail);
  if (parsed.class === 'SinkFailure' && parsed.detail?.recordHex) {
    err.record = Uint8Array.from(Buffer.from(parsed.detail.recordHex, 'hex'));
  }
  return err;
}

function wrap(f) {
  try {
    return f();
  } catch (e) {
    throw typed(e);
  }
}

// ---- loading (3.13.2) ---------------------------------------------------

function platformName() {
  const { platform, arch } = process;
  if (platform === 'linux') {
    // The C library decides the package (gnu or musl). The diagnostic
    // report names it; it runs once, on Linux only, and without the
    // network section, the costly part, where Node allows leaving it out.
    // The setting is restored afterwards, so other code's reports are
    // unaffected.
    const report = process.report;
    // An own accessor of process.report: writing it back calls its setter.
    const had = report && Object.hasOwn(report, 'excludeNetwork') ? report.excludeNetwork : undefined;
    if (had !== undefined) report.excludeNetwork = true;
    const glibc = report?.getReport?.().header?.glibcVersionRuntime;
    if (had !== undefined) report.excludeNetwork = had;
    return `linux-${arch}-${glibc ? 'gnu' : 'musl'}`;
  }
  if (platform === 'win32') return `win32-${arch}-msvc`;
  return `${platform}-${arch}`;
}

function load() {
  const name = platformName();
  // A local build (`make bindings`) sits beside this file.
  const local = join(__dirname, `rustev.${name}.node`);
  if (existsSync(local)) {
    try {
      return require(local);
    } catch (e) {
      // A local build that does not load (corrupt, or built for another
      // ABI) is a typed failure naming it, never an untyped one.
      throw new classes.InternalError('local_build_unloadable', { path: local, reason: String(e) });
    }
  }
  const pkg = `@rustev/rustev-${name}`;
  // Absent is one failure, decided by resolution alone; installed but not
  // loadable (corrupt, built for another ABI, or missing a dependency) is
  // another, and is named as such.
  let resolved;
  try {
    resolved = require.resolve(pkg);
  } catch {
    throw new classes.PlatformPackageMissing('platform_package_missing', { package: pkg });
  }
  try {
    return require(resolved);
  } catch (e) {
    throw new classes.InternalError('platform_package_unloadable', { package: pkg, reason: String(e) });
  }
}
const native = load();

// ---- documents ----------------------------------------------------------

/** Documents cross as UTF-8 canonical JSON bytes or a string; an object is
 * serialized with JSON.stringify and parsed on the Rust side by the bounded
 * parser (3.2.1). */
function bytes(doc) {
  if (doc instanceof Uint8Array) return doc;
  if (typeof doc === 'string') return Buffer.from(doc, 'utf8');
  return Buffer.from(JSON.stringify(doc), 'utf8');
}

// ---- seams (3.6) ---------------------------------------------------------

/** A bound of 1 to 65,536 (spec 027, 3.6.2; spec 063, 3.5.1 and 3.6). Checked here because a
 * number that is no 32-bit integer changes when it crosses to the native
 * layer; that layer checks the range again. */
function bound(field, value) {
  if (!Number.isInteger(value) || value < 1 || value > 65_536) {
    throw new classes.ConfigRefused('out_of_range', { field, min: 1, max: 65_536, value });
  }
  return value;
}

/** An integer from `min` to `max`, checked here for the same reason. A bound
 * of the runtime also passes at 0, which the runtime refuses as `zero_bound`;
 * a `sinkTimeoutMs` of 0 is valid and gives a delivery no time. */
function sized(field, value, min = 0, max = 0xffff_ffff) {
  if (!Number.isInteger(value) || value < min || value > max) {
    throw new classes.ConfigRefused('out_of_range', { field, min, max, value });
  }
  return value;
}

function sinkSeam(sink) {
  const calls = aborts();
  return {
    queueCapacity: bound('sink.queueCapacity', sink.queueCapacity),
    acceptsRun3: Boolean(sink.acceptsRun3),
    deliver: async (call) => {
      const signal = calls.start(call.callId);
      try {
        return await sink.deliver(call.record, {
          decisionId: call.decisionId,
          remainingMs: call.remainingMs,
          signal,
          traceparent: call.traceparent ?? undefined,
        });
      } finally {
        calls.end(call.callId);
      }
    },
    abort: (callId) => calls.abort(callId),
  };
}

function contextSeam(source) {
  const calls = aborts();
  return {
    queueCapacity: bound('contextSource.queueCapacity', source.queueCapacity),
    fetch: async (call) => {
      const signal = calls.start(call.callId);
      try {
        const snapshot = await source.fetch(call.fields, {
          decisionId: call.decisionId,
          remainingMs: call.remainingMs,
          signal,
          traceparent: call.traceparent ?? undefined,
        });
        // A source that resolves with nothing broke its contract; that is
        // said plainly, and the decision is ContextUnavailable.
        if (snapshot == null) throw new Error('the context source resolved with no snapshot');
        return bytes(snapshot);
      } finally {
        calls.end(call.callId);
      }
    },
    abort: (callId) => calls.abort(callId),
  };
}

/** The `AbortController`s of one seam's calls in flight, by call id. */
function aborts() {
  const controllers = new Map();
  // An abort and its call reach JavaScript through two separate queues, so
  // the abort can arrive first: it is remembered, and the call starts with
  // its signal already aborted.
  // Kept briefly: an abort that crossed with its call's answer (the call
  // already done) is never consumed, and is pruned after a minute (checked
  // whenever a call starts or an abort arrives).
  const abortedEarly = new Map();
  const prune = () => {
    const stale = Date.now() - 60_000;
    for (const [id, at] of abortedEarly) if (at < stale) abortedEarly.delete(id);
  };
  return {
    start(id) {
      const controller = new AbortController();
      controllers.set(id, controller);
      if (abortedEarly.delete(id)) controller.abort();
      // Pruned whenever a call starts too, so stale entries never outlive
      // a minute of activity.
      prune();
      return controller.signal;
    },
    end(id) {
      controllers.delete(id);
    },
    abort(id) {
      prune();
      const controller = controllers.get(id);
      if (controller) controller.abort();
      else abortedEarly.set(id, Date.now());
    },
  };
}

/** An asynchronous host callback (spec 063 3.4) whose Promise stays
 * reachable until it settles. A host may drop its own Promise with no way
 * left to settle it; the engine would then collect it with the native
 * layer's settlement handler, which reads as a settlement, where 3.4.5 has
 * the call end at its deadline and stay in `abandonedPending`. Holding the
 * Promise given to the native layer, not the host's, covers every value the
 * host can return, a thenable included. */
function held(fn) {
  const pending = new Set();
  return (call) => {
    const answer = fn(call);
    pending.add(answer);
    const release = () => pending.delete(answer);
    answer.then(release, release);
    return answer;
  };
}

function backendSeam(b) {
  const calls = aborts();
  return {
    descriptor: bytes(b.descriptor),
    costModel: JSON.stringify(b.costModel),
    costBound: JSON.stringify(b.costBound),
    maxConcurrency: sized('backend.maxConcurrency', b.maxConcurrency),
    queueCapacity: bound('backend.queueCapacity', b.queueCapacity),
    infer: async (call) => {
      const signal = calls.start(call.attemptId);
      try {
        const answer = await b.infer({
          attemptId: call.attemptId,
          projection: call.projection,
          remainingMs: call.remainingMs,
          reservedBound: JSON.parse(call.reservedBound),
          principalHandle: call.principalHandle,
          signal,
          traceparent: call.traceparent ?? undefined,
        });
        return {
          output: answer.output,
          charge: answer.charge,
          remote: answer.remote ?? 'finished',
        };
      } catch (e) {
        if (e instanceof SeamFailure) {
          return {
            failure: { class: e.failureClass, detail: e.message },
            charge: e.charge,
            remote: e.remote,
            cancel: e.failureClass === 'cancelled' ? (e.cancel ?? 'stopped') : undefined,
          };
        }
        throw e;
      } finally {
        calls.end(call.attemptId);
      }
    },
    abort: (attemptId) => calls.abort(attemptId),
  };
}

/** A host acquisition source (spec 063, 3.5). Its `acquire` is called as
 * an asynchronous host callback (3.4): a synchronous throw is a rejection,
 * a non-Promise value a resolved Promise. A page crosses unchanged (an
 * object serialized with JSON.stringify) and the core validates it; a
 * thrown `SeamFailure` keeps its class (`transient`, `overloaded`,
 * `permanent`, `denied`), charge and, after an abort, its `cancel`. */
function sourceSeam(s) {
  const calls = aborts();
  return {
    descriptor: bytes(s.descriptor),
    maxConcurrency: bound('acquisitionSource.maxConcurrency', s.maxConcurrency),
    queueCapacity: bound('acquisitionSource.queueCapacity', s.queueCapacity),
    acquire: held(async (call) => {
      const signal = calls.start(call.attemptId);
      try {
        const answer = await s.acquire({
          decisionId: call.decisionId,
          operation: call.operation,
          request: call.request,
          requestId: call.requestId,
          attemptId: call.attemptId,
          remainingMs: call.remainingMs,
          principalHandle: call.principalHandle,
          signal,
          traceparent: call.traceparent ?? undefined,
        });
        return {
          page: answer?.page == null ? undefined : bytes(answer.page),
          charge: answer?.charge == null ? undefined : JSON.stringify(answer.charge),
        };
      } catch (e) {
        if (e instanceof SeamFailure) {
          return {
            failure: String(e.failureClass),
            detail: e.message,
            charge: e.charge == null ? undefined : JSON.stringify(e.charge),
            cancel: e.cancel ?? undefined,
          };
        }
        throw e;
      } finally {
        calls.end(call.attemptId);
      }
    }),
    abort: (attemptId) => calls.abort(attemptId),
  };
}

/** The host store (spec 063, 3.6). Each method is an asynchronous host
 * callback (3.4) given an `AbortSignal`; the native layer bounds every
 * answer, and a throw, a rejection or an answer out of bounds is a
 * `StoreFailure` under the plan's `on_store_failure`, never a hit. */
function storeSeam(st) {
  const calls = aborts();
  const method = (fn) => held(async (call) => {
    const signal = calls.start(call.callId);
    try {
      return await fn(call, {
        remainingMs: call.remainingMs ?? undefined,
        signal,
        traceparent: call.traceparent ?? undefined,
      });
    } finally {
      calls.end(call.callId);
    }
  });
  const bytesOrNull = (b) => {
    if (b == null) return undefined;
    if (!(b instanceof Uint8Array)) throw new TypeError('get resolved bytes that are not a Uint8Array or null');
    return b;
  };
  return {
    contract: JSON.stringify(st.contract ?? null),
    queueCapacity: bound('store.queueCapacity', st.queueCapacity),
    get: method(async (c, base) => {
      const a = await st.get({ ...base, namespace: c.namespace, scope: c.scope, keyId: c.keyId });
      return {
        bytes: bytesOrNull(a?.bytes),
        namespaceGeneration: a?.generations?.namespace,
        scopeGeneration: a?.generations?.scope,
      };
    }),
    put: method(async (c, base) => {
      const answer = await st.put({
        ...base,
        namespace: c.namespace,
        keyId: c.keyId,
        bytes: c.bytes,
        terms: {
          scope: c.scope,
          generations: { namespace: c.namespaceGeneration, scope: c.scopeGeneration },
          maxScopeBytes: c.maxScopeBytes,
          maxNamespaceBytes: c.maxNamespaceBytes,
          expiresMs: c.expiresMs,
        },
      });
      return { put: typeof answer === 'string' ? answer : undefined };
    }),
    delete: method(async (c, base) => {
      await st.delete({ ...base, namespace: c.namespace, keyId: c.keyId });
      return {};
    }),
    invalidate: method(async (c, base) => {
      const selector = c.selectorScope == null ? 'namespace' : { scope: c.selectorScope };
      const a = await st.invalidate({ ...base, namespace: c.namespace, selector });
      return { generation: a?.generation, removed: a?.removed };
    }),
    abort: (callId) => calls.abort(callId),
  };
}

const utf8 = (b) => Buffer.from(b).toString('utf8');

/** A host scorer (spec 041, 3.9.1). It is given the parsed case and
 * proposal views, and in `call` their canonical bytes, the remaining
 * deadline and an `AbortSignal`. Its answer is `{ score }` or
 * `{ unscored }`; the native layer records anything else as
 * `invalid_score`, and a throw or rejection as `scorer_failed`. */
function scorerSeam(s) {
  const calls = aborts();
  return {
    descriptor: bytes(s.descriptor),
    queueCapacity: bound('scorer.queueCapacity', s.queueCapacity),
    maxConcurrency: bound('scorer.maxConcurrency', s.maxConcurrency),
    score: async (call) => {
      const signal = calls.start(call.callId);
      try {
        const answer = await s.score(JSON.parse(utf8(call.caseView)), JSON.parse(utf8(call.proposalView)), {
          remainingMs: call.remainingMs ?? undefined,
          signal,
          raw: { caseView: call.caseView, proposalView: call.proposalView },
        });
        // A non-finite score has no JSON form: it crosses as null, which
        // is outside every output.
        if (answer !== null && typeof answer === 'object' && typeof answer.score === 'number' && !Number.isFinite(answer.score)) {
          return { ...answer, score: null };
        }
        return answer ?? null;
      } finally {
        calls.end(call.callId);
      }
    },
    abort: (callId) => calls.abort(callId),
  };
}

// ---- the engine (3.3) ----------------------------------------------------

// While any decision is in flight the process stays alive: the seams'
// threadsafe functions are weak (an idle engine never holds the event loop),
// so this one referenced timer stands for the work Rust is doing.
let inFlight = 0;
let keepAlive = null;
function begin() {
  if (inFlight++ === 0) keepAlive = setInterval(() => {}, 1 << 30);
}
function end() {
  if (--inFlight === 0) {
    clearInterval(keepAlive);
    keepAlive = null;
  }
}

const TRACEPARENT = /^00-(?!0{32})[0-9a-f]{32}-(?!0{16})[0-9a-f]{16}-[0-9a-f]{2}$/;

class PlanHandle {
  #engine;
  #native;
  constructor(engine, nativePlan) {
    this.#engine = engine;
    this.#native = nativePlan;
  }
  get planId() {
    return this.#native.planId;
  }
  get raw() {
    return this.#native.raw;
  }
  /** Invalidate this plan's reusable results in every tier (spec 063,
   * 3.6.4), or one authorized scope of them with `principalHandle`. The
   * store call is bounded by `timeoutMs` (1 to 600,000, default 30,000);
   * a failed or timed-out store call resolves `complete: false` with
   * `persistent: 'pending'`. `null` for a plan without an optimization
   * namespace. */
  async invalidate({ principalHandle, timeoutMs = 30_000 } = {}) {
    if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 600_000) {
      throw new classes.ConfigRefused('out_of_range', { field: 'timeoutMs', min: 1, max: 600_000 });
    }
    begin();
    try {
      return (await this.#native.invalidate(principalHandle == null ? undefined : bytes(principalHandle), timeoutMs)) ?? null;
    } catch (e) {
      throw typed(e);
    } finally {
      end();
    }
  }

  /** Decide one request (3.3.3); an unresolved outcome is a value. */
  async decide(request, options = {}) {
    if (options.traceparent !== undefined && !TRACEPARENT.test(options.traceparent)) {
      throw new classes.InvalidTraceContext('invalid_traceparent', { traceparent: options.traceparent });
    }
    // 049 3.4.2: validated even when telemetry is absent.
    if (options.tracestate !== undefined &&
        (typeof options.tracestate !== 'string' || options.traceparent === undefined ||
         options.tracestate.length > 512 || /[^\x20-\x7e]/.test(options.tracestate))) {
      throw new classes.InvalidTraceContext('invalid_tracestate', { field: 'tracestate' });
    }
    const cancel = wrap(() => natives.get(this.#engine).cancelHandle());
    running.get(this.#engine).add(cancel);
    const signal = options.signal;
    // An already-aborted signal aborts before admission (3.5.3).
    if (signal?.aborted) cancel.raise();
    const onAbort = () => cancel.raise();
    signal?.addEventListener('abort', onAbort, { once: true });
    begin();
    try {
      const r = await this.#native.decide(
        {
          decisionId: request.decisionId,
          snapshot: request.snapshot === undefined ? undefined : bytes(request.snapshot),
          traceparent: options.traceparent,
          tracestate: options.tracestate,
          evaluationTimeMs: request.evaluationTimeMs,
          deadlineMs: options.deadlineMs ?? request.deadlineMs,
          principalHandle: options.principalHandle,
          capture: options.capture,
        },
        cancel,
      );
      if (r.failure != null) {
        const error = typed(new Error(r.failure));
        if (r.capture != null) error.capture = r.capture;
        throw error;
      }
      const judgment = r.judgment ?? null;
      // Spec 079 3.2: the text result's record canonical bytes, parsed as
      // the judgment is; null without a generate step or when cancelled.
      const text = r.text ?? null;
      return {
        completion: r.completion,
        ...(r.capture == null ? {} : { capture: r.capture }),
        ...(r.trace == null ? {} : { trace: r.trace }),
        judgment: judgment && JSON.parse(Buffer.from(judgment).toString('utf8')),
        evidence: JSON.parse(Buffer.from(r.evidence).toString('utf8')),
        text: text && JSON.parse(Buffer.from(text).toString('utf8')),
        // The native layer returns the delivery as a JSON string.
        delivery: JSON.parse(r.delivery),
        raw: { judgment, evidence: r.evidence, text },
      };
    } catch (e) {
      throw typed(e);
    } finally {
      end();
      running.get(this.#engine).delete(cancel);
      signal?.removeEventListener('abort', onAbort);
    }
  }
}

/** Each engine's cancellation handles of decisions in flight (3.9.2): held
 * here, out of reach of code using the engine, so nothing can drop one
 * before shutdown raises it. */
const running = new WeakMap();
// Live runs cancel before the drain window (067 3.6.4).
const liveRuns = new WeakMap();

/** Each engine's native binding, likewise out of reach: code using an
 * engine cannot replace what its plans decide through. */
const natives = new WeakMap();

/** Each engine's scorer seams, by the host's scorer object (041 3.9). */
const scorerSeams = new WeakMap();

class Engine {
  constructor(nativeEngine) {
    natives.set(this, nativeEngine);
    running.set(this, new Set());
    liveRuns.set(this, new Set());
    scorerSeams.set(this, new WeakMap());
  }

  /** Create an engine (3.3); every refusal happens before any thread. */
  static async create(options) {
    // Required: there is no default runtime configuration.
    if (options.runtime === undefined || options.runtime === null) {
      throw new classes.ConfigRefused('missing_runtime', { field: 'runtime' });
    }
    const rt = options.runtime;
    // Required too: there is no default sink.
    if (options.sink === undefined || options.sink === null) {
      throw new classes.ConfigRefused('missing_sink', { field: 'sink' });
    }
    return wrap(
      () =>
        new Engine(
          native.Engine.create(
            {
              maxInFlight: sized('maxInFlight', rt.maxInFlight),
              maxQueued: sized('maxQueued', rt.maxQueued),
              maxParallelRequests: sized('maxParallelRequests', rt.maxParallelRequests),
              sinkTimeoutMs: sized('sinkTimeoutMs', rt.sinkTimeoutMs),
              workerThreads: sized('workerThreads', rt.workerThreads ?? 2, 1, 64),
              blockingThreads: sized('blockingThreads', rt.blockingThreads ?? 4, 1, 512),
              clock: options.clock ?? 'system',
            },
            sinkSeam(options.sink),
            (options.rulesBackends ?? []).map((r, i) => ({
              program: bytes(r.program),
              maxConcurrency: sized(`rulesBackends[${i}].maxConcurrency`, r.maxConcurrency),
            })),
            (options.backends ?? []).map(backendSeam),
            options.contextSource ? contextSeam(options.contextSource) : undefined,
            telemetryOptions(options.telemetry),
            localEmbedSet(options.localEmbedBackends),
            options.acquisitionSources ? options.acquisitionSources.map(sourceSeam) : undefined,
            options.store ? storeSeam(options.store) : undefined,
          ),
        ),
    );
  }

  /** Compile a definition and prepare the plan (3.3.1), on the engine's
   * blocking pool (3.5.2); given `plan` instead, load that compiled plan
   * against the descriptors and calibrations, as the CLI's `run` does. */
  async compile({ definition, plan, descriptors = [], calibrations = [], sources }) {
    const profiled = profileInputs(arguments[0]);
    if (profiled) {
      try {
        return new PlanHandle(this, await natives.get(this).prepareProfileAsync(profiled.inputs, profiled.args));
      } catch (e) { throw typed(e); }
    }
    // Refused here, as `compileSync` refuses it, before any native call.
    if ((definition == null) === (plan == null)) {
      throw new classes.InvalidDocument('invalid_document', 'compile takes exactly one of a definition and a plan');
    }
    try {
      const p = await natives.get(this).prepareAsync(
        definition == null ? undefined : bytes(definition),
        plan == null ? undefined : bytes(plan),
        descriptors.map(bytes),
        calibrations.map(bytes),
        sources == null ? undefined : sources.map(bytes),
      );
      return new PlanHandle(this, p);
    } catch (e) {
      throw typed(e);
    }
  }

  /** `compile` on the calling thread: blocking, bounded by the same parse
   * limits (3.5.2). */
  compileSync({ definition, plan, descriptors = [], calibrations = [], sources }) {
    const profiled = profileInputs(arguments[0]);
    if (profiled) return wrap(() => new PlanHandle(this, natives.get(this).prepareProfile(profiled.inputs, profiled.args)));
    return wrap(() => {
      if ((definition == null) === (plan == null)) {
        throw new classes.InvalidDocument('invalid_document', 'compile takes exactly one of a definition and a plan');
      }
      const ds = descriptors.map(bytes);
      const cs = calibrations.map(bytes);
      const ss = sources == null ? undefined : sources.map(bytes);
      const p =
        plan != null
          ? natives.get(this).load(bytes(plan), ds, cs, ss)
          : natives.get(this).compile(bytes(definition), ds, cs, ss);
      return new PlanHandle(this, p);
    });
  }

  /** A durable live evaluation over registered host backends. */
  async liveRun(options) {
    const { signal, ...args } = options;
    const cancel = wrap(() => natives.get(this).cancelHandle());
    running.get(this).add(cancel);
    liveRuns.get(this).add(cancel);
    if (signal?.aborted) cancel.raise();
    const onAbort = () => cancel.raise();
    signal?.addEventListener('abort', onAbort, { once: true });
    begin();
    try {
      const result = await natives.get(this).liveRun(args, cancel);
      return { ...result, journal: result.journal ?? null };
    } catch (e) {
      throw typed(e);
    } finally {
      end();
      running.get(this).delete(cancel);
      liveRuns.get(this).delete(cancel);
      signal?.removeEventListener('abort', onAbort);
    }
  }

  /** A pure command through the shared surface, on the blocking pool: the
   * CLI's exit code, its output bytes and the artifacts it published. */
  async command(name, inputs, args) {
    try {
      return await natives.get(this).commandAsync(name, named(inputs), args);
    } catch (e) {
      throw typed(e);
    }
  }

  /** A pure command on the calling thread (blocking). */
  commandSync(name, inputs, args) {
    return wrap(() => natives.get(this).command(name, named(inputs), args));
  }

  /** `profile check` (pure, synchronous) and `plan diff` (blocking pool),
   * through `profile::check` and `plan_diff::diff` (063 3.3). */
  profileCheck(inputs, args) {
    return this.commandSync('profileCheck', inputs, args);
  }
  planDiff(inputs, args) {
    return this.command('planDiff', inputs, args);
  }

  /** `plan check` and `plan show`: pure, synchronous (3.3). */
  check(inputs, args) {
    return this.commandSync('check', inputs, args);
  }
  show(inputs, args) {
    return this.commandSync('show', inputs, args);
  }
  /** Offline replay, evaluation, gates and calibration (3.3): `nowMs` is
   * always an explicit argument. */
  replay(inputs, args) {
    return this.command('replay', inputs, args);
  }
  /** `args.scores` names the inputs holding scores documents (041 3.10). */
  evaluate(inputs, args) {
    return this.command('eval', inputs, args);
  }
  /** `rustev eval views` (041 3.10.3): `args.out` names one artifact. */
  evalViews(inputs, args) {
    return this.command('evalViews', inputs, args);
  }

  /** Score a `rustev.score-views/1` document with a host scorer (041 3.9):
   * one call per entry, at most the scorer's `maxConcurrency` at once, each
   * bounded by `deadlineMs` and `signal`. Every `scoreViews` with the same
   * scorer object shares one seam and its queue. */
  async scoreViews(views, scorer, options = {}) {
    if (scorer === null || typeof scorer !== 'object' || typeof scorer.score !== 'function') {
      throw new classes.ConfigRefused('missing_scorer', { field: 'scorer.score' });
    }
    const n = natives.get(this);
    const seams = scorerSeams.get(this);
    let seam = seams.get(scorer);
    if (seam === undefined) {
      seam = wrap(() => n.scorer(scorerSeam(scorer)));
      seams.set(scorer, seam);
    }
    const cancel = wrap(() => n.cancelHandle());
    running.get(this).add(cancel);
    const signal = options.signal;
    if (signal?.aborted) cancel.raise();
    const onAbort = () => cancel.raise();
    signal?.addEventListener('abort', onAbort, { once: true });
    begin();
    try {
      const raw = await n.scoreViews(bytes(views), seam, options.deadlineMs, cancel);
      return { scores: JSON.parse(utf8(raw)), raw };
    } catch (e) {
      throw typed(e);
    } finally {
      end();
      running.get(this).delete(cancel);
      signal?.removeEventListener('abort', onAbort);
    }
  }
  gate(inputs, args) {
    return this.command('gate', inputs, args);
  }
  calibrateFit(inputs, args) {
    return this.command('calibrateFit', inputs, args);
  }
  calibrateQualify(inputs, args) {
    return this.command('calibrateQualify', inputs, args);
  }
  /** Spec 063, 3.9: the repeatability commands, each the CLI command of
   * the same name; `evaluate` with `repeatConfig` is `eval --repeat-config`.
   * Directories are input prefixes, outputs artifacts, `nowMs` an argument;
   * `not_reproducible`, `none_qualified` and `unknown` are results. */
  evalCandidates(inputs, args) {
    return this.command('evalCandidates', inputs, args);
  }
  baselineRecord(inputs, args) {
    return this.command('baselineRecord', inputs, args);
  }
  evalReproducibility(inputs, args) {
    return this.command('evalReproducibility', inputs, args);
  }
  evalDiff(inputs, args) {
    return this.command('evalDiff', inputs, args);
  }
  gateSelect(inputs, args) {
    return this.command('gateSelect', inputs, args);
  }
  evalRepeatImport(inputs, args) {
    return this.command('evalRepeatImport', inputs, args);
  }

  /** Explain retained evidence without executing a decision (040 3.15.2). */
  async explain(evidence, query, options = {}) {
    const inputs = {};
    const put = (name, value) => {
      if (!(value instanceof Uint8Array)) throw new classes.InvalidInput('invalid-options', { field: name });
      inputs[name] = value;
      return name;
    };
    const pack = (e, prefix) => {
      if (!e || typeof e !== 'object' || Array.isArray(e)) throw new classes.InvalidInput('invalid-options', { field: prefix });
      return Object.fromEntries(Object.entries(e).map(([k, v]) => [k, put(`${prefix}.${k}`, v)]));
    };
    if (!options || typeof options !== 'object' || Array.isArray(options)) throw new classes.InvalidInput('invalid-options', 'options must be an object');
    const { resolve, ...opts } = options;
    for (const key of Object.keys(opts)) if (opts[key] === undefined) opts[key] = null;
    if (Object.hasOwn(options, 'resolve') && typeof resolve !== 'function') throw new classes.InvalidInput('invalid-options', { field: 'resolve' });
    if (Object.hasOwn(opts, 'redaction')) opts.redaction = put('redaction', opts.redaction);
    const q = query && typeof query === 'object' && Object.hasOwn(query, 'diff')
      ? { ...query, diff: { ...query.diff, other: pack(query.diff?.other, 'b') } } : query;
    return wrap(() => native.explain(inputs, { evidence: pack(evidence, 'a'), query: q, options: opts }, resolve));
  }

  /** Bounded exchange forwarding (049 3.5.2). */
  recordExchange(record) {
    return wrap(() => natives.get(this).recordExchange(bytes(record)));
  }

  /** Export failures are counted outcomes (049 3.5.3). */
  async flushTelemetryMetrics() {
    try { return await natives.get(this).flushTelemetryMetrics(); }
    catch (e) { throw typed(e); }
  }

  advanceClock(ms) {
    return wrap(() => natives.get(this).advanceClock(ms));
  }

  clockSleepers() {
    return natives.get(this).clockSleepers();
  }

  /** How far ahead each pending timer of a manual clock is due. */
  clockDelays() {
    return natives.get(this).clockDelays();
  }

  /** An operator view, not evidence (3.9.3). */
  gauges() {
    return natives.get(this).gauges();
  }

  /** The same view every `everyMs` (100 to 3,600,000) through a bounded,
   * drop-oldest queue of capacity 1: a slow callback sees the latest
   * snapshot, never a backlog. Returns the unsubscribe function. */
  onGauges(cb, { everyMs }) {
    if (!Number.isInteger(everyMs) || everyMs < 100 || everyMs > 3_600_000) {
      throw new classes.ConfigRefused('out_of_range', { field: 'everyMs', min: 100, max: 3_600_000 });
    }
    let pending = null;
    let busy = false;
    const drain = async () => {
      busy = true;
      while (pending !== null) {
        const g = pending;
        pending = null;
        try {
          await cb(g);
        } catch {
          // A subscriber's failure never reaches the engine.
        }
      }
      busy = false;
    };
    const timer = setInterval(() => {
      pending = this.gauges();
      if (!busy) drain();
    }, everyMs);
    timer.unref();
    return () => clearInterval(timer);
  }

  /** Stop admission and cancel live runs at once; wait for decisions up to `drainMs`
   * (0 to 600,000), then raise cancellation on the rest, which end with
   * the runtime's honest cancellation evidence (3.9.2). */
  async shutdown({ drainMs = 0 } = {}) {
    if (!Number.isInteger(drainMs) || drainMs < 0 || drainMs > 600_000) {
      throw new classes.ConfigRefused('out_of_range', { field: 'drainMs', min: 0, max: 600_000 });
    }
    const lateCount = () => this.gauges().seams.reduce((n, s) => n + s.lateResolutionsDiscarded, 0);
    const lateBefore = lateCount();
    let active = natives.get(this).shutdown();
    const cancelledRuns = new Set(liveRuns.get(this));
    for (const c of cancelledRuns) c.raise();
    const until = Date.now() + drainMs;
    while (active > 0 && Date.now() < until) {
      await new Promise((r) => setTimeout(r, 5));
      active = natives.get(this).shutdown();
    }
    const live = running.get(this);
    const cancelled = new Set([...cancelledRuns, ...live]).size;
    for (const c of live) c.raise();
    // Wait for cancellation to be recorded, including live checkpoints and
    // abandoned host replies. Keep the existing bounded decision settle wait.
    const settleBy = Date.now() + 30_000;
    let remaining = natives.get(this).shutdown();
    while (remaining > 0 && Date.now() < settleBy) {
      await new Promise((r) => setTimeout(r, 5));
      remaining = natives.get(this).shutdown();
    }
    // 049 3.5.5: telemetry receives only the remaining drain budget.
    let telemetryUnflushed;
    try { telemetryUnflushed = await natives.get(this).shutdownTelemetry(Math.max(0, until - Date.now())); }
    catch (e) { throw typed(e); }
    // Host replies still unsettled after their runtime attempts were abandoned.
    const abandonedPending = this.gauges().seams.reduce((n, s) => n + (s.abandonedPending ?? 0), 0);
    return { telemetryUnflushed, drained: active === 0, cancelled, lateDiscarded: lateCount() - lateBefore, stillRunning: remaining, abandonedPending };
  }
}

// ---- the local semantic backend (spec 011, 3.17.1) ------------------------

/** Each opened local backend's native handle, out of reach of code using it. */
const localHandles = new WeakMap();
const localToken = Symbol('LocalEmbedBackend');

/** The local semantic backend of spec 011, opened from a bundle directory
 * the host provisioned. It registers on an engine like a rules backend
 * (`localEmbedBackends`); it is a Rust backend, not a host seam. In a build
 * without the `local-embed` feature `open` rejects with `ConfigRefused`
 * `feature_disabled`, and `features().localEmbed` is false. */
class LocalEmbedBackend {
  constructor(token, handle) {
    if (token !== localToken) throw new TypeError('LocalEmbedBackend is made by LocalEmbedBackend.open');
    localHandles.set(this, handle);
  }

  /** Verify the bundle and start the workers (011 3.7.1), off the
   * JavaScript thread. A setup refusal is `ConfigRefused` whose code is the
   * 3.7.2 setup code and whose detail names the item. */
  static async open(config) {
    if (config === null || typeof config !== 'object' || Array.isArray(config)) {
      throw new classes.ConfigRefused('out_of_range', { field: 'localEmbed' });
    }
    try {
      return new LocalEmbedBackend(localToken, await native.openLocalEmbed(config));
    } catch (e) {
      throw typed(e);
    }
  }

  /** The descriptor derived from the bundle's manifest, canonical bytes. */
  get descriptor() {
    return localHandles.get(this).descriptor;
  }

  /** The bundle's `ArtifactId`. */
  get artifact() {
    return localHandles.get(this).artifact;
  }
}

function localEmbedSet(registrations) {
  const set = new native.LocalEmbedSet();
  for (const [i, r] of (registrations ?? []).entries()) {
    const handle = r !== null && typeof r === 'object' ? localHandles.get(r.backend) : undefined;
    if (handle === undefined) {
      throw new classes.ConfigRefused('out_of_range', { field: `localEmbedBackends[${i}].backend` });
    }
    if (!Number.isInteger(r.maxConcurrency) || r.maxConcurrency < 0 || r.maxConcurrency > 0xffff_ffff) {
      throw new classes.ConfigRefused('out_of_range', { field: `localEmbedBackends[${i}].maxConcurrency` });
    }
    set.add(handle, r.maxConcurrency);
  }
  return set;
}

/** What this build of the addon contains. */
function features() {
  return native.features();
}

// 049 3.2: documents and secret bytes cross separately from option JSON.
function telemetryOptions(t) {
  if (t === undefined) return undefined;
  if (t === null || typeof t !== 'object' || Array.isArray(t)) {
    throw new classes.ConfigRefused('out_of_range', { field: 'telemetry' });
  }
  if (t.key !== undefined && !(t.key?.bytes instanceof Uint8Array)) {
    throw new classes.ConfigRefused('out_of_range', { field: 'telemetry.key.bytes' });
  }
  const exporter = t.exporter;
  if (exporter?.caPem !== undefined && !(exporter.caPem instanceof Uint8Array)) {
    throw new classes.ConfigRefused('out_of_range', { field: 'telemetry.exporter.caPem' });
  }
  const headers = exporter?.headers;
  if (headers !== undefined && (headers === null || typeof headers !== 'object' ||
      Array.isArray(headers) || ![Object.prototype, null].includes(Object.getPrototypeOf(headers)) ||
      Object.values(headers).some((v) => typeof v !== 'string'))) {
    throw new classes.ConfigRefused('out_of_range', { field: 'telemetry.exporter.headers' });
  }
  let policy;
  if (t.policy !== undefined) {
    try { policy = bytes(t.policy); }
    catch { throw new classes.InvalidDocument('invalid_document', { field: 'telemetry.policy' }); }
  }
  return {
    config: { ...t, exporter: exporter && { ...exporter, headers: undefined, caPem: undefined }, policy: undefined, key: t.key === undefined ? undefined : { keyId: t.key.keyId } },
    policy,
    key: t.key?.bytes,
    headers,
    caPem: exporter?.caPem,
  };
}

function named(inputs) {
  const out = {};
  for (const [k, v] of Object.entries(inputs)) out[k] = bytes(v);
  return out;
}

module.exports = {
  Engine,
  PlanHandle,
  LocalEmbedBackend,
  features,
  RustevError,
  SeamFailure,
  version: native.version,
  ...classes,
};

// Spec 063: usage is checked before serializing any supplied document.
function profileInputs(a) {
  const has = k => a[k] !== undefined && a[k] !== null;
  const invalid = field => { throw new classes.InvalidDocument('invalid_document', field); };
  if (has('definition') && has('definitions')) invalid('definitions with definition');
  // Spec 073, 3.3.1: an empty list of documents is as none supplied.
  const supplied = k => has(k) && !(Array.isArray(a[k]) && a[k].length === 0);
  const withPlan = ['definitions', 'profile', 'profileBases', 'variant', 'definitionVersion'].find(has)
    ?? ['extractRules', 'templates'].find(supplied);
  if (has('plan') && withPlan) invalid(`plan with ${withPlan}`);
  // Spec 073, 3.3.4: extraction programs and templates reach only a concrete
  // definition's compile; an instantiation named here is refused before any parse.
  const documents = ['extractRules', 'templates'].find(supplied);
  if (documents) {
    const instantiation = ['profile', 'profileBases', 'variant', 'definitionVersion'].find(has)
      ?? (Array.isArray(a.definitions) && a.definitions.length > 1 ? 'definitions' : undefined);
    if (instantiation) invalid(`${documents} with ${instantiation}`);
  }
  if (!has('profile')) {
    for (const k of ['profileBases', 'definitionVersion']) if (has(k)) invalid(k);
    if (Array.isArray(a.definitions) && a.definitions.length > 1) invalid('definitions requires profile');
  }
  for (const k of ['definitions', 'profileBases']) {
    if (has(k) && (!Array.isArray(a[k]) || a[k].length < 1 || a[k].length > 64)) invalid(k);
  }
  for (const k of ['variant', 'definitionVersion']) if (has(k) && typeof a[k] !== 'string') invalid(k);
  if (has('plan')) return null;
  if (!has('definition') && !has('definitions')) invalid('definition or definitions required');
  const inputs = {}, args = {};
  for (const k of ['definition', 'profile', 'execution']) {
    if (has(k)) { inputs[k] = bytes(a[k]); args[k] = k; }
  }
  for (const k of ['definitions', 'profileBases', 'descriptors', 'calibrations', 'sources', 'extractRules', 'templates']) {
    if (has(k)) {
      if (!Array.isArray(a[k])) invalid(k);
      args[k] = a[k].map((d, i) => { const key = `${k}/${i}`; inputs[key] = bytes(d); return key; });
    }
  }
  for (const k of ['variant', 'definitionVersion']) if (has(k)) args[k] = a[k];
  return { inputs, args };
}
