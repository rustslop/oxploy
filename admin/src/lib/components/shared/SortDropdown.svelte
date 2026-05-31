<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (sort select)
  //! References: ArrowUpDown + Select pattern for sorting

  Sort selector dropdown with direction support.
  Visual parity: matches Dokploy's sort select in projects/show.tsx exactly —
  same ArrowUpDown icon, same Select component, same min-w-48 container,
  same "{field}-{direction}" value format.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import ArrowUpDown from "@lucide/svelte/icons/arrow-up-down";

	// ── Types ────────────────────────────────────────────────────────────

	export interface SortOption {
		/** Unique value in "{field}-{direction}" format, e.g. "name-asc", "createdAt-desc" */
		value: string;
		/** Human-readable label, e.g. "Name (A-Z)", "Newest first" */
		label: string;
	}

	export interface SortDropdownProps {
		/** Current sort value (two-way bindable), format: "{field}-{direction}" */
		value?: string;
		/** Available sort options */
		options: SortOption[];
		/** Placeholder text when no sort is selected */
		placeholder?: string;
		/** Whether to show the ArrowUpDown icon (default true, matches Dokploy) */
		showIcon?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Whether the dropdown is disabled */
		disabled?: boolean;
	}

	let {
		value = $bindable(""),
		options,
		placeholder = "Sort by...",
		showIcon = true,
		class: className,
		disabled = false,
	}: SortDropdownProps = $props();

	function handleValueChange(newValue: string) {
		value = newValue;
	}
</script>

<!--
  Visual parity: matches Dokploy's projects/show.tsx sort section exactly.
  Same "flex items-center gap-2 min-w-48" container, same ArrowUpDown icon,
  same Select component styling.
-->
<div class={cn("flex items-center gap-2 min-w-48", className)}>
	{#if showIcon}
		<ArrowUpDown class="size-4 text-muted-foreground" />
	{/if}
	<Select {value} onValueChange={handleValueChange}>
		<SelectTrigger class="w-full" {disabled}>
			<SelectValue {placeholder} />
		</SelectTrigger>
		<SelectContent>
			{#each options as option (option.value)}
				<SelectItem value={option.value}>
					{option.label}
				</SelectItem>
			{/each}
		</SelectContent>
	</Select>
</div>
