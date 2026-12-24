import { constants } from "node:fs";
import { access, realpath, stat } from "node:fs/promises";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";
import { fileURLToPath } from "node:url";

import { NotInstalled } from "./errors.ts";

export type Env = Readonly<Record<string, string | undefined>>;

type Candidate =
  | { $: "Explicit"; path: string }
  | { $: "Path"; path: string }
  | { $: "Installed"; path: string };

export async function findEukhe(bin: string | undefined, env: Env): Promise<string> {
  const candidates = candidatesOf(bin, env);
  const self = await ownLauncher();
  for (const candidate of candidates) {
    if (await isUsable(candidate, self)) return candidate.path;
  }
  throw new NotInstalled(candidates.map((candidate) => candidate.path));
}

export function installedLauncher(env: Env): string {
  return join(env["EUKHE_INSTALL_BIN_DIR"] ?? join(homedir(), ".local", "bin"), "eukhe");
}

function candidatesOf(bin: string | undefined, env: Env): readonly Candidate[] {
  const fromEnv = env["EUKHE_BIN"];
  const explicit = bin ?? (fromEnv === undefined || fromEnv === "" ? undefined : fromEnv);
  if (explicit !== undefined) return [{ $: "Explicit", path: explicit }];
  const onPath = (env["PATH"] ?? "")
    .split(delimiter)
    .filter((dir) => dir !== "")
    .map((dir): Candidate => ({ $: "Path", path: join(dir, "eukhe") }));
  return [...onPath, { $: "Installed", path: installedLauncher(env) }];
}

async function isUsable(candidate: Candidate, self: string): Promise<boolean> {
  if (!(await isExecutableFile(candidate.path))) return false;
  switch (candidate.$) {
    case "Explicit":
    case "Installed":
      return true;
    case "Path":
      return (await realpath(candidate.path)) !== self;
    default: {
      const _: never = candidate;
      return _;
    }
  }
}

async function isExecutableFile(path: string): Promise<boolean> {
  try {
    await access(path, constants.X_OK);
    return (await stat(path)).isFile();
  } catch {
    return false;
  }
}

async function ownLauncher(): Promise<string> {
  const path = fileURLToPath(new URL("./cli.js", import.meta.url));
  try {
    return await realpath(path);
  } catch {
    return path;
  }
}
