/** Whether the global search is open. The search box of the header and the Ctrl+K or Cmd+K key open it. */
export const search = $state({ open: false });

export function openSearch(): void {
	search.open = true;
}
