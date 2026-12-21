// The dynamic workflow script API, over the `wf.*` host globals. The tool
// declares `args` and `__wfLimits` before this prelude and runs the
// script's body after it, all in one async function body.
const __wfQueue: (() => void)[] = [];
let __wfFree = __wfLimits.concurrency;
let __wfOrdinal = 0;
let __wfSpawned = 0;
let __wfPhase: string | null = null;
const __wfSeen = new Map<string, number>();
const __wfIgnore = () => undefined;
const __wfUpdates: Promise<undefined>[] = [];
// The writing agents called since the last microtask: one group.
let __wfBatch: AgentWriter[] | null = null;
// Readers and writers, including calls queued for a shared permit.
let __wfActive = 0;
let __wfSettlements = 0;
// Slot waiters can run after unused reservations return; budget waiters
// require a real agent settlement, not another planning reservation.
let __wfWaiting: BatchWaiter[] = [];
// The errors the run's problems hold: a refused group rejects each of its
// agents with one error.
const __wfReported = new Set<unknown>();
const __wfPending = new Set<Promise<unknown>>();

function __wfTrack<T>(work: Promise<T>): Promise<T> {
	__wfPending.add(work);
	work.then(
		() => __wfPending.delete(work),
		() => __wfPending.delete(work),
	);
	return work;
}

async function __wfSettled(): Promise<void> {
	let updates = 0;
	do {
		await Promise.all([...__wfPending].map((work) => work.then(__wfIgnore, __wfIgnore)));
		const pending = __wfUpdates.slice(updates);
		updates = __wfUpdates.length;
		await Promise.all(pending);
	} while (__wfPending.size > 0 || updates !== __wfUpdates.length);
}

function __wfAcquire(): Promise<void> {
	if (__wfFree > 0) {
		__wfFree -= 1;
		return Promise.resolve();
	}
	return new Promise<void>((resolve) => __wfQueue.push(resolve));
}

function __wfReturnSlots(count: number) {
	for (let slot = 0; slot < count; slot += 1) {
		const next = __wfQueue.shift();
		if (next === undefined) {
			__wfFree += 1;
		} else {
			next();
		}
	}
	__wfWake();
}

function __wfRelease() {
	__wfSettlements += 1;
	__wfReturnSlots(1);
}

function __wfWake() {
	const waiting = __wfWaiting;
	__wfWaiting = [];
	for (const waiter of waiting) {
		switch (waiter.kind) {
			case "slots":
				__wfStartBatch(waiter.group);
				break;
			case "budget":
				if (waiter.settled === __wfSettlements) {
					__wfWaiting.push(waiter);
				} else {
					__wfStartBatch(waiter.group);
				}
				break;
		}
	}
}

// Join the group of the writing agents called in this turn of the script:
// the group starts once the turn yields, so `parallel()` and the first
// stage of `pipeline()` start their writing agents together.
function __wfJoinBatch(request: AgentRequest): Promise<AgentAnswer> {
	let batch = __wfBatch;
	if (batch === null) {
		const started: AgentWriter[] = [];
		batch = started;
		__wfBatch = started;
		void Promise.resolve().then(() => {
			__wfBatch = null;
			__wfStartBatch(started);
		});
	}
	const joined = batch;
	return new Promise<AgentAnswer>((resolve, reject) => {
		joined.push({ request, resolve, reject });
	});
}

// Check the whole group, reserve a concurrency-sized writing wave and
// defer only while another agent can release budget. A settlement during
// the host request retries immediately instead of losing its wakeup.
function __wfStartBatch(group: AgentWriter[]) {
	if (__wfFree === 0) {
		__wfWaiting.push({ kind: "slots", group });
		return;
	}
	const slots = Math.min(__wfFree, group.length);
	__wfFree -= slots;
	const settled = __wfSettlements;
	wf.batch({
		agents: group.map((writer) => writer.request),
		active: __wfActive,
		slots,
	}).then(
		(reply) => {
			const deferred = new Set(reply.deferred);
			const running = new Set(reply.running);
			const now = group.filter((writer) => !deferred.has(writer.request.ordinal));
			const later = group.filter((writer) => deferred.has(writer.request.ordinal));
			for (const writer of now) {
				if (running.has(writer.request.ordinal)) {
					__wfRunWriter(writer);
				} else {
					wf.agent(writer.request).then(writer.resolve, writer.reject);
				}
			}
			__wfReturnSlots(slots - running.size);
			if (later.length === 0) {
				return;
			}
			if (now.length > 0 || __wfSettlements !== settled) {
				__wfStartBatch(later);
			} else {
				__wfWaiting.push({ kind: "budget", group: later, settled });
			}
		},
		(error: unknown) => {
			__wfReturnSlots(slots);
			for (const writer of group) {
				writer.reject(error);
			}
		},
	);
}

function __wfRunWriter(writer: AgentWriter) {
	__wfActive += 1;
	wf.agent(writer.request).then(
		(answer) => {
			__wfActive -= 1;
			__wfRelease();
			writer.resolve(answer);
		},
		(error: unknown) => {
			__wfActive -= 1;
			__wfRelease();
			writer.reject(error);
		},
	);
}

// Every reader and writer uses the same run-level concurrency permit.
async function __wfRun(request: AgentRequest): Promise<AgentAnswer> {
	__wfActive += 1;
	await __wfAcquire();
	try {
		return await wf.agent(request);
	} finally {
		__wfActive -= 1;
		__wfRelease();
	}
}

// Record why a slot of `parallel()` or an item of `pipeline()` became
// `null`, once per error: the run's report lists it.
function __wfProblem(where: string, error: unknown): null {
	if (__wfReported.has(error)) {
		return null;
	}
	__wfReported.add(error);
	const text =
		error instanceof Error ? (error.name === "Error" ? error.message : `${error.name}: ${error.message}`) : String(error);
	const done = wf.problem({ message: `${where}: ${text}` });
	__wfUpdates.push(done);
	done.then(__wfIgnore, __wfIgnore);
	return null;
}

const budget = Object.freeze({
	size: __wfLimits.size,
	concurrency: __wfLimits.concurrency,
	writers: __wfLimits.writers,
	spawned: () => __wfSpawned,
});

function phase(title: string): Promise<undefined> {
	__wfPhase = String(title);
	const done = wf.phase({ title: __wfPhase });
	__wfUpdates.push(done);
	done.then(__wfIgnore, __wfIgnore);
	return done;
}

function log(message: unknown): Promise<undefined> {
	const done = wf.log({ message: typeof message === "string" ? message : JSON.stringify(message) });
	__wfUpdates.push(done);
	done.then(__wfIgnore, __wfIgnore);
	return done;
}

function agent(prompt: string, opts?: AgentOptions): Promise<unknown> {
	const work = __wfAgent(prompt, opts).catch((error: unknown) => {
		__wfProblem("agent", error);
		throw error;
	});
	return __wfTrack(work);
}

async function __wfAgent(prompt: string, opts?: AgentOptions): Promise<unknown> {
	if (typeof prompt !== "string" || prompt.trim() === "") {
		throw new TypeError("agent(prompt, opts): prompt must be a non-empty string");
	}
	if (opts !== undefined && (typeof opts !== "object" || opts === null || Array.isArray(opts))) {
		throw new TypeError("agent(prompt, opts): opts must be an object");
	}
	const options = Object.assign({}, opts);
	if (options.phase === undefined && __wfPhase !== null) {
		options.phase = __wfPhase;
	}
	const ordinal = ++__wfOrdinal;
	const identity = JSON.stringify([prompt, options]);
	const occurrence = __wfSeen.get(identity) ?? 0;
	__wfSeen.set(identity, occurrence + 1);
	const request: AgentRequest = { ordinal, occurrence, prompt, options };
	const answer =
		options.scope !== undefined && options.scope !== null
			? await __wfJoinBatch(request)
			: await __wfRun(request);
	if (!answer.cached) {
		__wfSpawned += 1;
	}
	if (!answer.ok) {
		throw new Error(`agent ${ordinal} failed; see workflow problems`);
	}
	return answer.result;
}

function parallel<T>(thunks: (() => T | PromiseLike<T>)[]): Promise<(T | null)[]> {
	if (!Array.isArray(thunks)) {
		throw new TypeError("parallel(thunks) takes an array of functions");
	}
	return __wfTrack(Promise.all(
		thunks.map((thunk, slot) => {
			try {
				return Promise.resolve(thunk()).then(
					(value) => (value === undefined ? null : value),
					(error: unknown) => __wfProblem(`parallel slot ${slot}`, error),
				);
			} catch (error) {
				return Promise.resolve(__wfProblem(`parallel slot ${slot}`, error));
			}
		}),
	));
}

function pipeline(items: unknown[], ...stages: PipelineStage[]): Promise<unknown[]> {
	if (!Array.isArray(items)) {
		throw new TypeError("pipeline(items, ...stages) takes an array of items");
	}
	return __wfTrack(Promise.all(
		items.map(async (item, index) => {
			let value = item;
			for (const [at, stage] of stages.entries()) {
				try {
					value = await stage(value, item, index);
				} catch (error) {
					return __wfProblem(`pipeline item ${index} stage ${at + 1}`, error);
				}
			}
			return value === undefined ? null : value;
		}),
	));
}
