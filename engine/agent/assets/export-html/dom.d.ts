
type SessionDataScript = HTMLScriptElement & { readonly textContent: string };

type TreeSearchInput = {
  addEventListener(type: "input", listener: (event: Event & { readonly target: HTMLInputElement }) => void): void;
} & HTMLInputElement;

// oxlint-disable-next-line typescript/consistent-type-definitions -- merges into the DOM lib's Document
interface Document {
  getElementById(elementId: "session-data"): SessionDataScript;
  getElementById(elementId: "tree-search"): TreeSearchInput;
  getElementById(
    elementId: "sidebar-overlay" | "sidebar-resizer" | "tree-container" | "tree-status" | "header-container" | "messages",
  ): HTMLDivElement;
  getElementById(elementId: "sidebar" | "content"): HTMLElement;
  getElementById(elementId: "hamburger" | "sidebar-close"): HTMLButtonElement;
}

// oxlint-disable-next-line typescript/consistent-type-definitions -- merges into the DOM lib's Window
interface Window {
  getSelection(): Selection;
  downloadSessionJson: () => void;
}

// oxlint-disable-next-line typescript/consistent-type-definitions -- merges into the ES lib's DateConstructor
interface DateConstructor {
  new (value: string | null): Date;
}

// oxlint-disable-next-line typescript/consistent-type-definitions -- merges into the DOM lib's URLSearchParams
interface URLSearchParams {
  set(name: string, value: string | null): void;
}
