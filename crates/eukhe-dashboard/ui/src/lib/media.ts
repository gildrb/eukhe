import { useEffect, useState } from "react";

export function mediaQuery(rule: string): string {
  return rule.replace(/^@media /, "");
}

export function useMedia(rule: string): boolean {
  const query = mediaQuery(rule);
  const [matches, setMatches] = useState(() => matchMedia(query).matches);
  useEffect(() => {
    const list = matchMedia(query);
    const sync = () => setMatches(list.matches);
    sync();
    list.addEventListener("change", sync);
    return () => list.removeEventListener("change", sync);
  }, [query]);
  return matches;
}
