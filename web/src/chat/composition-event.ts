/** Safari can end IME composition just before dispatching its confirming key event. */
export function confirmsComposition(event: KeyboardEvent): boolean {
  // oxlint-disable-next-line typescript/no-deprecated
  return event.isComposing || event.keyCode === 229;
}
