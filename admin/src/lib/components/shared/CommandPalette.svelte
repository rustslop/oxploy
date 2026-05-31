<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/search-command.tsx
  //! Also references: dokploy/apps/dokploy/components/ui/command.tsx

  Reusable command palette dialog accessible via Cmd+K / Ctrl+K.
  Wraps the shadcn-svelte command primitives with fuzzy matching,
  keyboard navigation, and grouped result rendering.

  Visual parity: matches Dokploy's SearchCommand — same dialog overlay,
  same input styling, same item layout, same separator placement.
-->
<script lang="ts">
	import {
		CommandDialog,
		CommandInput,
		CommandList,
		CommandEmpty,
		CommandGroup,
		CommandItem,
		CommandSeparator,
	} from "$lib/components/ui/command";
	import { cn } from "$lib/utils.js";

	// ── Types ────────────────────────────────────────────────────────────

	/** A single selectable entry in the command palette. */
	export interface CommandPaletteEntry {
		/** Unique identifier for this entry. */
		id: string;
		/** Display label. */
		label: string;
		/** Optional secondary text shown below the label. */
		description?: string;
		/** Group heading this entry belongs to. Entries with the same group
		 *  are rendered together under one CommandGroup. */
		group: string;
		/** Optional icon component (e.g. a lucide icon). */
		icon?: typeof import("lucide-svelte").House;
		/** Additional text included in fuzzy matching but not displayed. */
		keywords?: string[];
		/** Called when the user selects this entry. */
		onSelect: () => void;
	}

	export interface CommandPaletteProps {
		/** Whether the palette is currently open (two-way bindable). */
		open?: boolean;
		/** Keyboard shortcut key. Defaults to "k". Triggers on Cmd+<key> / Ctrl+<key>. */
		shortcutKey?: string;
		/** Placeholder text for the search input. */
		placeholder?: string;
		/** Empty-state message when no results match the query. */
		emptyMessage?: string;
		/** Entries to display in the palette. */
		entries?: CommandPaletteEntry[];
		/** Additional CSS class for the dialog. */
		class?: string;
		/** Fired when the open state changes (e.g. user pressed Escape). */
		onOpenChange?: (value: boolean) => void;
	}

	// ── Props ────────────────────────────────────────────────────────────

	let {
		open = $bindable(false),
		shortcutKey = "k",
		placeholder = "Search projects, services, or navigate...",
		emptyMessage = "No results found.",
		entries = [],
		class: className = "",
		onOpenChange,
	}: CommandPaletteProps = $props();

	// ── Internal state ──────────────────────────────────────────────────

	let query = $state("");
	let selectedIndex = $state(0);

	// ── Keyboard shortcut (Cmd+K / Ctrl+K) ──────────────────────────────

	$effect(() => {
		function handleGlobalKeydown(e: KeyboardEvent) {
			if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === shortcutKey.toLowerCase()) {
				e.preventDefault();
				setOpen(!open);
			}
		}
		window.addEventListener("keydown", handleGlobalKeydown);
		return () => window.removeEventListener("keydown", handleGlobalKeydown);
	});

	// ── Fuzzy matching ──────────────────────────────────────────────────

	/**
	 * Simple fuzzy matcher: checks if every character in the query appears
	 * in order within the text. Falls back to case-insensitive includes
	 * for short queries (2 chars or less).
	 */
	function fuzzyMatch(text: string, q: string): boolean {
		const t = text.toLowerCase();
		const normalized = q.toLowerCase().trim();
		if (!normalized) return true;

		// Fast path for short queries
		if (normalized.length <= 2) {
			return t.includes(normalized);
		}

		// Substring check first (most common match)
		if (t.includes(normalized)) return true;

		// Fuzzy character-by-character match
		let qi = 0;
		for (let ti = 0; ti < t.length && qi < normalized.length; ti++) {
			if (t[ti] === normalized[qi]) qi++;
		}
		return qi === normalized.length;
	}

	/** Check if an entry matches the current query across all searchable fields. */
	function entryMatches(entry: CommandPaletteEntry, q: string): boolean {
		if (fuzzyMatch(entry.label, q)) return true;
		if (entry.description && fuzzyMatch(entry.description, q)) return true;
		if (entry.group && fuzzyMatch(entry.group, q)) return true;
		if (entry.keywords) {
			for (const kw of entry.keywords) {
				if (fuzzyMatch(kw, q)) return true;
			}
		}
		return false;
	}

	// ── Filtered & grouped entries ──────────────────────────────────────

	let filteredEntries = $derived(
		query ? entries.filter((e) => entryMatches(e, query)) : entries,
	);

	/** Group entries by their `group` field, preserving insertion order. */
	let grouped = $derived.by(() => {
		const order: string[] = [];
		const map = new Map<string, CommandPaletteEntry[]>();
		for (const entry of filteredEntries) {
			const g = entry.group;
			if (!map.has(g)) {
				map.set(g, []);
				order.push(g);
			}
			map.get(g)!.push(entry);
		}
		return order.map((g) => ({ heading: g, items: map.get(g)! }));
	});

	/** Flat list of filtered entries for index-based keyboard navigation. */
	let flatList = $derived(filteredEntries);

	// ── Open/close helpers ──────────────────────────────────────────────

	function setOpen(value: boolean) {
		open = value;
		if (value) {
			query = "";
			selectedIndex = 0;
		}
		onOpenChange?.(value);
	}

	// ── Keyboard navigation ─────────────────────────────────────────────

	function handleDialogKeydown(e: KeyboardEvent) {
		const total = flatList.length;
		if (total === 0) return;

		if (e.key === "ArrowDown") {
			e.preventDefault();
			selectedIndex = (selectedIndex + 1) % total;
		} else if (e.key === "ArrowUp") {
			e.preventDefault();
			selectedIndex = (selectedIndex - 1 + total) % total;
		} else if (e.key === "Enter") {
			e.preventDefault();
			const entry = flatList[selectedIndex];
			if (entry) {
				entry.onSelect();
				setOpen(false);
			}
		}
	}

	/** Activate an entry by its flat index. */
	function activateAt(index: number) {
		const entry = flatList[index];
		if (entry) {
			entry.onSelect();
			setOpen(false);
		}
	}
</script>

<CommandDialog {open} onOpenChange={(v: boolean) => setOpen(v)}>
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<!-- svelte-ignore a11y_interactive_supports_focus -->
	<div role="listbox" onkeydown={handleDialogKeydown}>
		<CommandInput
			bind:value={query}
			{placeholder}
		/>

		<CommandList>
			{#if flatList.length === 0}
				<CommandEmpty>{emptyMessage}</CommandEmpty>
			{/if}

			{#each grouped as group, groupIndex (group.heading)}
				{#if groupIndex > 0}
					<CommandSeparator />
				{/if}
				<CommandGroup heading={group.heading}>
					{#each group.items as entry, i}
						{@const flatIndex = flatList.indexOf(entry)}
						{@const isSelected = flatIndex === selectedIndex}
						{@const Icon = entry.icon}
						<CommandItem
							selected={isSelected}
							onclick={() => activateAt(flatIndex)}
							onmouseenter={() => (selectedIndex = flatIndex)}
						>
							{#if Icon}
								<Icon class="size-4 text-muted-foreground mr-2" />
							{/if}
							<div class="flex flex-col gap-0.5">
								<span>{entry.label}</span>
								{#if entry.description}
									<span class="text-xs text-muted-foreground">{entry.description}</span>
								{/if}
							</div>
						</CommandItem>
					{/each}
				</CommandGroup>
			{/each}
		</CommandList>
	</div>
</CommandDialog>
