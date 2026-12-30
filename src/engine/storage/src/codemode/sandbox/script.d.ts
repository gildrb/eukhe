
type HostFunction = (...args: unknown[]) => Promise<unknown>;

type Pending = { resolve: (value: unknown) => void; reject: (error: unknown) => void };

type ImageFields = { readonly image_url?: unknown; readonly type?: unknown; readonly data?: unknown };

type ImageArgument = string | ImageFields | number | bigint | boolean | symbol | null | undefined;

type StoreWrite = [key: string] | [key: string, json: string];

declare const ownKeyOf: unique symbol;

type OwnKey<T> = (string | symbol) & { readonly [ownKeyOf]: T };

declare namespace Reflect {
  function ownKeys<T extends object>(target: T): OwnKey<T>[];
}

type KeyedMap<K, V> = Omit<Map<K, V>, "has" | "set"> & {
  has<Q extends K>(key: Q): this is { readonly get: (key: Q) => V } & KeyedMap<K, V>;
  set<Q extends K>(key: Q, value: V): asserts this is { readonly get: (key: Q) => V } & KeyedMap<K, V>;
};

interface MapConstructor {
  new <K, V, Kind>(entries?: Iterable<readonly [K, V]> | null, ...keyed: Kind extends "keyed" ? [] : [never]): KeyedMap<K, V>;
}

interface IteratorConstructor {
  from(value: { next(): unknown }): IteratorObject<unknown, unknown, unknown>;
}

interface ObjectConstructor {
  getOwnPropertyDescriptors(o: unknown): { [key: PropertyKey]: PropertyDescriptor };
  getOwnPropertyDescriptor<K extends PropertyKey>(o: { readonly [P in K]: unknown }, p: K): PropertyDescriptor;
  getOwnPropertyDescriptor<T extends object>(o: T, p: OwnKey<T>): PropertyDescriptor;
}
