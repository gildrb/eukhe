// Inserted inside the immutable prelude's store closure only for explicit
// v1 completion replay. Loaded values stay intact; only applied writes end.
declare const writes: Map<string, string | undefined>;

Object.defineProperty(globalThis, "__codemodeStoreBoundaryV1", {
  value: () => {
    writes.clear();
  },
});
