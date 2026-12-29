type Sheet = { add: (css: string) => void; remove: () => void };

export function stylesheetSingleton(): Sheet {
  return { add() {}, remove() {} };
}

export function styleHookSingleton(): (styles: string, isDynamic?: boolean) => void {
  return () => {};
}

export function styleSingleton(): (props: { styles: string; dynamic?: boolean }) => null {
  return () => null;
}
