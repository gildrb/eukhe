
const __wfLegacyPending = new Set();
const __wfLegacyErrors = [];
let __wfLegacyLive = false;
let __wfLegacyDraining = false;

function __wfLegacyAnswer(answer) {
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

function __wfLegacyTrack(work) {
  __wfLegacyPending.add(work);
  work.then(
    () => {
      __wfLegacyPending.delete(work);
      if (__wfLegacyLive || __wfLegacyDraining) {
        __wfLegacyWake();
      }
    },
    (error) => {
      __wfLegacyPending.delete(work);
      __wfLegacyErrors.push(error);
      if (__wfLegacyLive || __wfLegacyDraining) {
        __wfLegacyWake();
      }
    },
  );
  return work;
}

function agent(prompt, opts) {
  return __wfLegacyTrack(__wfLegacyAgent(prompt, opts));
}

function parallel(thunks) {
  return __wfLegacyTrack(__wfLegacyParallel(thunks));
}

function pipeline(items, ...stages) {
  return __wfLegacyTrack(__wfLegacyPipeline(items, ...stages));
}

async function __wfSettled() {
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
