import { resolveDailyTheme, type Preference, type Theme } from "./theme";
import { watchScheme } from "./theme-system";

/** One per daily UI. Keep entry scenes separate. No DOM or storage writes. */
export function createDailyTheme(
  update: (theme: Theme) => void,
  host?: Pick<Window, "matchMedia">,
) {
  let preference: Preference | undefined;
  let displayed: Theme | undefined;
  let previous: Theme | undefined;
  let stop: (() => void) | undefined;

  function show(theme: Theme) {
    if (theme === displayed) return;
    displayed = theme;
    if (theme !== "lunar-eclipse") previous = theme;
    update(theme);
  }

  function set(choice: Preference) {
    if (preference === choice) return;
    stop?.();
    stop = undefined;
    preference = choice;
    if (choice !== "system") {
      show(choice);
      return;
    }
    const unsubscribe = watchScheme(scheme => show(resolveDailyTheme(choice, scheme, previous)), host);
    // The initial synchronous update may itself change the choice or dispose the UI.
    if (preference === choice && !stop) stop = unsubscribe;
    else unsubscribe();
  }

  function dispose() {
    stop?.();
    stop = undefined;
    preference = displayed = previous = undefined;
  }

  return { set, dispose };
}
