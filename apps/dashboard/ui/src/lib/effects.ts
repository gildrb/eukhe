import { replies, run } from "./link.ts";
import { store } from "./store.ts";
import { withNote } from "./turn.ts";

export type Command =
  | { name: "effects" }
  | { name: "undo" }
  | { name: "diff"; all: boolean }
  | { name: "usage"; text: string };

export function parseCommand(text: string): Command | null {
  const [head, ...args] = text.trim().split(/\s+/);
  switch (head) {
    case "/effects":
      return args.length ? { name: "usage", text: "Usage: /effects" } : { name: "effects" };
    case "/undo":
      return args.length ? { name: "usage", text: "Usage: /undo" } : { name: "undo" };
    case "/diff": {
      if (!args.length) return { name: "diff", all: false };
      if (args.length === 1 && args[0]?.toLowerCase() === "all") return { name: "diff", all: true };
      return { name: "usage", text: "Usage: /diff [all]" };
    }
    default:
      return null;
  }
}

function show(kind: "output" | "error", text: string): void {
  store.set((state) =>
    state.session ? { session: withNote(state.session, kind, text, Date.now()) } : null,
  );
}

async function effectsText(): Promise<string> {
  const [ran, unknown] = await Promise.all([
    run({ type: "get_ran_effects" }).then(replies.text),
    run({ type: "get_unknown_effects" }).then(replies.text),
  ]);
  return [ran.text, unknown.text].filter(Boolean).join("\n");
}

export async function runCommand(command: Command): Promise<void> {
  try {
    switch (command.name) {
      case "effects":
        return show("output", await effectsText());
      case "undo":
        return show("output", (await run({ type: "undo_turn" }).then(replies.text)).text);
      case "diff": {
        const scope = command.all ? "all" : "turn";
        return show(
          "output",
          (await run({ type: "get_turn_diff", scope }).then(replies.text)).text,
        );
      }
      case "usage":
        return show("error", command.text);
    }
  } catch (error) {
    show("error", error instanceof Error ? error.message : String(error));
  }
}
