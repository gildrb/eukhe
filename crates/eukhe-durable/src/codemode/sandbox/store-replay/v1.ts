declare const writes: Map<string, string | undefined>;

Object.defineProperty(globalThis, "__codemodeStoreBoundaryV1", {
  value: () => {
    writes.clear();
  },
});
