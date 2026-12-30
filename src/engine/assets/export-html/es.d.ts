
type KeyedMap<K, V> = Omit<Map<K, V>, "has" | "set"> & {
  has<Q extends K>(key: Q): this is { readonly get: (key: Q) => V } & KeyedMap<K, V>;
  set<Q extends K>(key: Q, value: V): asserts this is { readonly get: (key: Q) => V } & KeyedMap<K, V>;
};

type NonEmptyArray<T> = { pop(): T } & [T, ...T[]];

// oxlint-disable-next-line typescript/consistent-type-definitions -- merges into the ES lib's MapConstructor
interface MapConstructor {
  new <K, V, Kind>(entries?: Iterable<readonly [K, V]> | null, ...keyed: Kind extends "keyed" ? [] : [never]): KeyedMap<K, V>;
}

// oxlint-disable-next-line typescript/consistent-type-definitions -- merges into the ES lib's String
interface String {
  split<S extends string>(separator: string extends S ? never : S extends "" ? never : S): NonEmptyArray<string>;
}
