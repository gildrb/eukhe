
type DeclaredTool = { name: string; jsName: string; description: string };

type DeclaredGlobal = { name: string; spread: boolean };

type OutputKind = "text" | "console" | "image";

type Bridge = {
  (kind: "call" | "global", id: number, name: string, args: string | undefined): void;
  (kind: "output", item: OutputKind, data: string, mimeType?: string): void;
  (kind: "done", ok: boolean, payload: string | undefined, writes?: string): void;
};

type Thrown = { readonly name?: unknown; readonly message?: unknown; readonly stack?: unknown } | null | undefined;

type HostApi = {
  setNow(ms: number): void;
  bridge(post: (text: string) => void): Bridge;
  describe(error: Thrown): string;
};

type Script = (tools: object, console: object) => Promise<unknown>;

type PreludeApi = {
  settle(id: number, ok: boolean, payload: string | undefined, propertiesJson: string | undefined): void;
  run(fn: Script): void;
  stalled(): boolean;
};
