export type Feature = "run_report" | "budget" | "acceptance" | "undo" | "diff" | "effects" | "model";

export const INSTALL_COMMAND = "npx eukhe install";

export const MINIMUM_EUKHE_VERSION = "0.10.81";

export const UPDATE_COMMAND = "eukhe update";

export type EukheFailure =
  | NotInstalled
  | TooOld
  | NotLoggedIn
  | Unsupported
  | UnknownModel
  | TurnInProgress
  | AgentFailed
  | AgentExited;

export abstract class EukheError extends Error {
  abstract readonly $: EukheFailure["$"];

  static override [Symbol.hasInstance]<T>(
    this: abstract new (...args: never) => T,
    value: unknown,
  ): value is EukheError extends T ? EukheFailure : T {
    return Function.prototype[Symbol.hasInstance].call(this, value);
  }
}

export class NotInstalled extends EukheError {
  readonly $ = "NotInstalled";
  readonly installCommand: string = INSTALL_COMMAND;
  readonly searched: readonly string[];
  constructor(searched: readonly string[]) {
    super(`eukhe is not installed (looked at ${searched.join(", ")}); install it with: ${INSTALL_COMMAND}`);
    this.searched = searched;
  }
}

export class TooOld extends EukheError {
  readonly $ = "TooOld";
  readonly found: string;
  readonly minimum: string = MINIMUM_EUKHE_VERSION;
  readonly updateCommand: string = UPDATE_COMMAND;
  constructor(found: string) {
    super(`eukhe ${found} is older than ${MINIMUM_EUKHE_VERSION}, the first release the SDK runs; update it with: ${UPDATE_COMMAND}`);
    this.found = found;
  }
}

export type Login = {
  command: string;
  slashCommand: string | null;
  instructions: string;
};

export class NotLoggedIn extends EukheError {
  readonly $ = "NotLoggedIn";
  readonly login: Login;
  constructor(login: Login) {
    super(`eukhe has no model provider login: ${login.instructions === "" ? `run ${login.command}` : login.instructions}`);
    this.login = login;
  }
}

export class Unsupported extends EukheError {
  readonly $ = "Unsupported";
  readonly feature: Feature;
  constructor(feature: Feature) {
    super(`the agent does not support ${feature}`);
    this.feature = feature;
  }
}

export class UnknownModel extends EukheError {
  readonly $ = "UnknownModel";
  readonly model: string;
  readonly available: readonly string[];
  constructor(model: string, available: readonly string[]) {
    super(`unknown model ${model}; available: ${available.join(", ")}`);
    this.model = model;
    this.available = available;
  }
}

export class TurnInProgress extends EukheError {
  readonly $ = "TurnInProgress";
  constructor() {
    super("a turn is already running in this session; wait for it to end or cancel it");
  }
}

export class AgentFailed extends EukheError {
  readonly $ = "AgentFailed";
  readonly method: string;
  readonly code: number;
  readonly data: unknown;
  constructor(method: string, code: number, message: string, data: unknown) {
    super(`${method} failed (${code}): ${message}`);
    this.method = method;
    this.code = code;
    this.data = data;
  }
}

export class AgentExited extends EukheError {
  readonly $ = "AgentExited";
  readonly exitCode: number | null;
  readonly signal: string | null;
  readonly stderr: string;
  constructor(exitCode: number | null, signal: string | null, stderr: string) {
    super(`eukhe exited (${exitDescription(exitCode, signal)})${stderr === "" ? "" : `: ${stderr}`}`);
    this.exitCode = exitCode;
    this.signal = signal;
    this.stderr = stderr;
  }
}

function exitDescription(exitCode: number | null, signal: string | null): string {
  if (exitCode !== null) return `code ${exitCode}`;
  if (signal !== null) return `signal ${signal}`;
  return "no exit status";
}
