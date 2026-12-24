const __wfQueue: (() => void)[] = [];
let __wfFree = __wfLimits.concurrency;
let __wfOrdinal = 0;
let __wfSpawned = 0;
let __wfPhase: string | null = null;
const __wfSeen = new Map<string, number>();
const __wfIgnore = () => undefined;
const __wfUpdates: Promise<undefined>[] = [];
let __wfBatch: AgentWriter[] | null = null;
let __wfWriting = 0;
let __wfWritten = 0;
let __wfWaiting: AgentWriter[][] = [];
const __wfReported = new Set<unknown>();

function __wfSettled(): Promise<undefined[]> {
	return Promise.all(__wfUpdates.map((update) => update.then(__wfIgnore, __wfIgnore)));
}

function __wfAcquire(): Promise<void> {
	if (__wfFree > 0) {
		__wfFree -= 1;
		return Promise.resolve();
	}
	return new Promise<void>((resolve) => __wfQueue.push(resolve));
}

function __wfRelease() {
	const next = __wfQueue.shift();
	if (next === undefined) {
		__wfFree += 1;
	} else {
		next();
	}
}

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

function __wfStartBatch(group: AgentWriter[]) {
	const written = __wfWritten;
	wf.batch({ agents: group.map((writer) => writer.request), writing: __wfWriting }).then(
		(reply) => {
			const deferred = new Set(reply.deferred);
			const now = group.filter((writer) => !deferred.has(writer.request.ordinal));
			const later = group.filter((writer) => deferred.has(writer.request.ordinal));
			for (const writer of now) {
				__wfRunWriter(writer);
			}
			if (later.length === 0) {
				return;
			}
			if (now.length > 0 || __wfWritten !== written) {
				__wfStartBatch(later);
			} else {
				__wfWaiting.push(later);
			}
		},
		(error: unknown) => {
			for (const writer of group) {
				writer.reject(error);
			}
		},
	);
}

function __wfRunWriter(writer: AgentWriter) {
	__wfWriting += 1;
	wf.agent(writer.request).then(
		(answer) => {
			__wfWriterSettled();
			writer.resolve(answer);
		},
		(error: unknown) => {
			__wfWriterSettled();
			writer.reject(error);
		},
	);
}

function __wfWriterSettled() {
	__wfWriting -= 1;
	__wfWritten += 1;
	const waiting = __wfWaiting;
	__wfWaiting = [];
	for (const group of waiting) {
		__wfStartBatch(group);
	}
}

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
	maxAgents: __wfLimits.maxAgents,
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

async function agent(prompt: string, opts?: AgentOptions): Promise<unknown> {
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
	if (options.scope !== undefined && options.scope !== null) {
		const answer = await __wfJoinBatch(request);
		if (!answer.cached) {
			__wfSpawned += 1;
		}
		return answer.result;
	}
	await __wfAcquire();
	try {
		const answer = await wf.agent(request);
		if (!answer.cached) {
			__wfSpawned += 1;
		}
		return answer.result;
	} finally {
		__wfRelease();
	}
}

function parallel<T>(thunks: (() => T | PromiseLike<T>)[]): Promise<(T | null)[]> {
	if (!Array.isArray(thunks)) {
		throw new TypeError("parallel(thunks) takes an array of functions");
	}
	return Promise.all(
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
	);
}

function pipeline(items: unknown[], ...stages: PipelineStage[]): Promise<unknown[]> {
	if (!Array.isArray(items)) {
		throw new TypeError("pipeline(items, ...stages) takes an array of items");
	}
	return Promise.all(
		items.map(async (item, index) => {
			let value = item;
			for (const [at, stage] of stages.entries()) {
				if (value === null || value === undefined) {
					return null;
				}
				try {
					value = await stage(value, item, index);
				} catch (error) {
					return __wfProblem(`pipeline item ${index} stage ${at + 1}`, error);
				}
			}
			return value === undefined ? null : value;
		}),
	);
}
