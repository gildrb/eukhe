
type Call = {
  <T, A extends unknown[], R>(fn: (this: T, ...args: A) => R, self: T, ...args: A): R;
  (fn: Function, self: unknown, ...args: unknown[]): unknown;
};

type Convertible = {
  readonly [Symbol.toPrimitive]?: ((this: Convertible, hint: string) => unknown) | null;
  readonly [method: string]: unknown;
};

type DateArgument = string | number | bigint | boolean | symbol | null | undefined | Convertible;

type DateUtc = { utc(...parts: DateArgument[]): number }["utc"];

interface Date {
  getYear(): number;
  setYear(year: unknown): number;
  [method: string]: (this: Date, ...args: never[]) => unknown;
}
