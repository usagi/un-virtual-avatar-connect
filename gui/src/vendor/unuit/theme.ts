/** UNArtDesign 1.0 and 1.1. Only the host reads, migrates or writes preferences. */
export type Theme = "lunar-eclipse" | "annular-eclipse" | "midnight-sun";
export type Preference = Theme | "system";
export type Scheme = "dark" | "light" | null | undefined;

/** Undefined means unrecognized. Keep the original value for diagnostics and rollback. */
export function parsePreference(raw: unknown): Preference | undefined {
  switch (raw) {
    case "lunar-eclipse":
    case "annular-eclipse":
    case "midnight-sun":
    case "system":
      return raw;
    default:
      return undefined;
  }
}

/** 1.0 display compatibility. Never persist the result in place of the preference. */
export function resolveTheme(preference: Preference | undefined, scheme?: Scheme): Theme {
  if (preference === "system") {
    if (scheme === "dark") return "annular-eclipse";
    if (scheme === "light") return "midnight-sun";
    return "lunar-eclipse";
  }
  return preference ?? "lunar-eclipse";
}

/** 1.1. Pass undefined only for a confirmed absent key. Reject corrupt or unknown input. */
export function parseDailyPreference(stored: unknown): Preference | undefined {
  return stored === undefined ? "system" : parsePreference(stored);
}

/** 1.1 daily UI only. Keep previous independent of entry scenes and persistent settings. */
export function resolveDailyTheme(preference: Preference, scheme?: Scheme, previous?: Theme): Theme {
  if (preference !== "system") return preference;
  if (scheme === "light") return "midnight-sun";
  if (scheme === "dark") return "annular-eclipse";
  return previous === "midnight-sun" ? previous : "annular-eclipse";
}
