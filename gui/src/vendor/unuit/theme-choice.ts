import type { Preference } from "./theme";

/** A stored lunar preference remains readable, but is not a new daily choice. */
export const dailyChoices = ["system", "annular-eclipse", "midnight-sun"] as const satisfies readonly Preference[];
export type DailyChoice = (typeof dailyChoices)[number];

/** Attach to mousedown on a theme button, not to click or the entire toolbar.
 * Keep the editor's focus and selection without blocking click or keyboard activation.
 */
export function preserveThemeEdit(event: MouseEvent): void {
  if (event.button !== 0 || !(event.currentTarget instanceof Element)) return;
  const active = event.currentTarget.ownerDocument.activeElement;
  if (active?.matches("input, textarea") || (active instanceof HTMLElement && active.isContentEditable)) {
    event.preventDefault();
  }
}
