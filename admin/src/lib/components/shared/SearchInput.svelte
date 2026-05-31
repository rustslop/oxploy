<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/focus-shortcut-input.tsx
  //! Also references: dokploy/apps/dokploy/utils/hooks/use-debounce.ts
  //! Used in: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (search filter bar)

  Debounced search input with keyboard shortcut focus support.
  Visual parity: matches Dokploy's FocusShortcutInput + Search icon pattern exactly —
  same input styling, same icon placement (right-aligned Search icon),
  same Cmd+K / Ctrl+K focus shortcut.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Input } from "$lib/components/ui/input";
	import Search from "@lucide/svelte/icons/search";
	import X from "@lucide/svelte/icons/x";

	// ── Props ────────────────────────────────────────────────────────────

	export interface SearchInputProps {
		/** Current search value (two-way bindable) */
		value?: string;
		/** Debounced search value — emitted after delay */
		debouncedValue?: string;
		/** Debounce delay in ms (default 500, matching Dokploy's useDebounce) */
		debounceMs?: number;
		/** Input placeholder */
		placeholder?: string;
		/** Enable Cmd+K / Ctrl+K shortcut to focus (default true) */
		enableShortcut?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Input name attribute */
		name?: string;
		/** Whether the input is disabled */
		disabled?: boolean;
	}

	let {
		value = $bindable(""),
		debouncedValue = $bindable(""),
		debounceMs = 500,
		placeholder = "Search...",
		enableShortcut = true,
		class: className,
		name = "search",
		disabled = false,
	}: SearchInputProps = $props();

	// ── Refs ─────────────────────────────────────────────────────────────

	let inputRef: HTMLInputElement | null = $state(null);

	// ── Debounce logic (matches Dokploy useDebounce) ─────────────────────

	let debounceTimer: ReturnType<typeof setTimeout> | null = null;

	function onInput(event: Event & { currentTarget: HTMLInputElement }) {
		const newValue = event.currentTarget.value;
		value = newValue;

		if (debounceTimer !== null) {
			clearTimeout(debounceTimer);
		}

		debounceTimer = setTimeout(() => {
			debouncedValue = newValue;
		}, debounceMs);
	}

	function clearSearch() {
		value = "";
		debouncedValue = "";
		if (debounceTimer !== null) {
			clearTimeout(debounceTimer);
			debounceTimer = null;
		}
		inputRef?.focus();
	}

	// ── Keyboard shortcut (matches Dokploy FocusShortcutInput) ──────────

	$effect(() => {
		if (!enableShortcut) return;

		function handleKeydown(e: KeyboardEvent) {
			const isMod = e.metaKey || e.ctrlKey;
			if (!isMod || e.code !== "KeyK") return;

			const target = e.target as HTMLElement | null;
			if (target) {
				const tag = target.tagName;
				if (
					target.isContentEditable ||
					tag === "INPUT" ||
					tag === "TEXTAREA" ||
					tag === "SELECT" ||
					target.getAttribute("role") === "textbox"
				)
					return;
			}

			e.preventDefault();
			inputRef?.focus();
		}

		window.addEventListener("keydown", handleKeydown);
		return () => window.removeEventListener("keydown", handleKeydown);
	});
</script>

<!--
  Visual parity: matches Dokploy's projects/show.tsx search bar exactly.
  Same relative container, same absolute-positioned Search icon on the right,
  same pr-10 padding to accommodate the icon.
-->
<div class={cn("relative", className)}>
	<Input
		bind:this={inputRef}
		type="text"
		{name}
		{placeholder}
		{disabled}
		value={value}
		oninput={onInput}
		class="pr-10"
	/>
	{#if value}
		<button
			type="button"
			class="absolute right-3 top-1/2 -translate-y-1/2 text-muted-foreground hover:text-foreground transition-colors"
			tabindex="-1"
			onclick={clearSearch}
			aria-label="Clear search"
		>
			<X class="size-4" />
		</button>
	{:else}
		<Search class="absolute right-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground pointer-events-none" />
	{/if}
</div>
