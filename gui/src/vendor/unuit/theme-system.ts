import type { Scheme } from "./theme";

/** Call only while following the system. Returns the host's cleanup function. */
export function watchScheme(
  update: (scheme: Scheme) => void,
  host: Pick<Window, "matchMedia"> | undefined = typeof window === "undefined" ? undefined : window,
): () => void {
  if (typeof host?.matchMedia !== "function") {
    update(null);
    return () => {};
  }
  const dark = host.matchMedia("(prefers-color-scheme: dark)");
  const light = host.matchMedia("(prefers-color-scheme: light)");
  let previous: Scheme;
  const refresh = () => {
    const scheme = dark.matches === light.matches ? null : dark.matches ? "dark" : "light";
    if (scheme !== previous) {
      previous = scheme;
      update(scheme);
    }
  };
  refresh();
  dark.addEventListener("change", refresh);
  light.addEventListener("change", refresh);
  return () => {
    dark.removeEventListener("change", refresh);
    light.removeEventListener("change", refresh);
  };
}
