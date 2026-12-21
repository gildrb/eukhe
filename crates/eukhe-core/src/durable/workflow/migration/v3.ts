// The v3 replay boundary: passive tracking keeps original Promise identities
// and adds no host call before historical completion or a newly live reply.
declare const __wfUpdates: Promise<undefined>[];
declare const __wfIgnore: () => undefined;
declare let __wfWritten: number;
declare let __wfWaiting: unknown[][];
declare function __wfStartBatch(group: unknown[]): void;
declare function __wfProblem(where: string, error: unknown): null;
declare function __wfLegacyAgent(prompt: string, opts?: object): Promise<unknown>;
declare function __wfLegacyParallel<T>(thunks: (() => T | PromiseLike<T>)[]): Promise<(T | null)[]>;
type LegacyStage = (value: unknown, item: unknown, index: number) => unknown;
declare function __wfLegacyPipeline(items: unknown[], ...stages: LegacyStage[]): Promise<unknown[]>;
declare const __wfLegacyStoreCommitted: boolean;
declare function __codemodeStoreBoundaryV1(): void;

const __wfLegacyPending = new Set<Promise<unknown>>();
const __wfLegacyErrors: unknown[] = [];
let __wfLegacyLive = false;
let __wfLegacyDraining = false;

function __wfLegacyAnswer<T extends { protocolVersion?: number }>(answer: T): T {
  if (answer.protocolVersion === 4) {
    __wfLegacyLive = true;
  }
  return answer;
}

function __wfLegacyWake() {
  __wfWritten += 1;
  const waiting = __wfWaiting;
  __wfWaiting = [];
  for (const group of waiting) {
    __wfStartBatch(group);
  }
}

function __wfLegacyTrack<T>(work: Promise<T>): Promise<T> {
  __wfLegacyPending.add(work);
  work.then(
    () => {
      __wfLegacyPending.delete(work);
      if (__wfLegacyLive || __wfLegacyDraining) {
        __wfLegacyWake();
      }
    },
    (error: unknown) => {
      __wfLegacyPending.delete(work);
      __wfLegacyErrors.push(error);
      if (__wfLegacyLive || __wfLegacyDraining) {
        __wfLegacyWake();
      }
    },
  );
  return work;
}

function agent(prompt: string, opts?: object): Promise<unknown> {
  return __wfLegacyTrack(__wfLegacyAgent(prompt, opts));
}

function parallel<T>(thunks: (() => T | PromiseLike<T>)[]): Promise<(T | null)[]> {
  return __wfLegacyTrack(__wfLegacyParallel(thunks));
}

function pipeline(items: unknown[], ...stages: LegacyStage[]): Promise<unknown[]> {
  return __wfLegacyTrack(__wfLegacyPipeline(items, ...stages));
}

async function __wfSettled(): Promise<void> {
  // Match v3's original update barrier before adding any new host call.
  await Promise.all(__wfUpdates.map((update) => update.then(__wfIgnore, __wfIgnore)));
  if (__wfLegacyStoreCommitted) {
    __codemodeStoreBoundaryV1();
  }
  __wfLegacyDraining = true;
  __wfLegacyWake();
  let updates = 0;
  let errors = 0;
  do {
    while (errors < __wfLegacyErrors.length) {
      __wfProblem("agent", __wfLegacyErrors[errors]);
      errors += 1;
    }
    if (__wfLegacyPending.size > 0) {
      await Promise.race([...__wfLegacyPending].map((work) => work.then(__wfIgnore, __wfIgnore)));
    }
    const pending = __wfUpdates.slice(updates);
    updates = __wfUpdates.length;
    await Promise.all(pending);
  } while (__wfLegacyPending.size > 0 || errors < __wfLegacyErrors.length || updates !== __wfUpdates.length);
}
