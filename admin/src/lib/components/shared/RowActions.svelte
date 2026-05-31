<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/swarm/applications/columns.tsx (Logs column)
  //! References: dokploy/apps/dokploy/components/proprietary/audit-logs/data-table.tsx (Columns dropdown)
  //! Used in: all data table rows that need per-row action menus

  Row-level actions dropdown menu with MoreHorizontal trigger.
  Visual parity: matches Dokploy's swarm/applications/columns.tsx action column exactly —
  same DropdownMenu + DropdownMenuTrigger with Button variant="ghost" h-8 w-8 p-0,
  same MoreHorizontal icon (h-4 w-4),
  same sr-only "Open menu" label,
  same DropdownMenuContent align="end" with DropdownMenuLabel "Actions".
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import MoreHorizontal from "@lucide/svelte/icons/more-horizontal";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface RowActionItem {
		/** Unique key for the action */
		key: string;
		/** Display label */
		label: string;
		/** Optional icon snippet rendered before the label */
		icon?: Snippet;
		/** Whether the action is disabled */
		disabled?: boolean;
		/** Whether this is a destructive action (shows in red) */
		destructive?: boolean;
		/** Click handler */
		onclick: () => void;
	}

	export interface RowActionsProps {
		/** List of action items to render */
		actions: RowActionItem[];
		/** Dropdown menu label (default "Actions", matches Dokploy) */
		label?: string;
		/** Alignment of the dropdown content (default "end") */
		align?: "start" | "center" | "end";
		/** Whether the trigger button is disabled */
		disabled?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Custom trigger content snippet (overrides default MoreHorizontal button) */
		trigger?: Snippet;
	}

	let {
		actions,
		label = "Actions",
		align = "end",
		disabled = false,
		class: className,
		trigger,
	}: RowActionsProps = $props();

	/**
	 * Separate actions into groups: normal actions and destructive actions.
	 * Destructive actions are rendered after a separator, matching Dokploy's pattern.
	 */
	let normalActions = $derived(actions.filter((a) => !a.destructive));
	let destructiveActions = $derived(actions.filter((a) => a.destructive));
	let hasDestructive = $derived(destructiveActions.length > 0);
</script>

<!--
  Visual parity: matches Dokploy's swarm/applications/columns.tsx Logs column exactly.
  Same DropdownMenu + DropdownMenuTrigger with Button variant="ghost" h-8 w-8 p-0,
  same sr-only "Open menu" span, same MoreHorizontal icon h-4 w-4,
  same DropdownMenuContent align="end" with DropdownMenuLabel.
-->
<DropdownMenu>
	<DropdownMenuTrigger>
		{#if trigger}
			{@render trigger()}
		{:else}
			<Button
				variant="ghost"
				class={cn("h-8 w-8 p-0", className)}
				{disabled}
			>
				<span class="sr-only">Open menu</span>
				<MoreHorizontal class="h-4 w-4" />
			</Button>
		{/if}
	</DropdownMenuTrigger>
	<DropdownMenuContent {align}>
		<DropdownMenuLabel>{label}</DropdownMenuLabel>
		{#each normalActions as action (action.key)}
			<DropdownMenuItem
				onclick={action.onclick}
				disabled={action.disabled}
				class="cursor-pointer"
			>
				{#if action.icon}
					{@render action.icon()}
				{/if}
				{action.label}
			</DropdownMenuItem>
		{/each}
		{#if hasDestructive}
			<DropdownMenuSeparator />
			{#each destructiveActions as action (action.key)}
				<DropdownMenuItem
					onclick={action.onclick}
					disabled={action.disabled}
					class="cursor-pointer text-destructive focus:text-destructive"
				>
					{#if action.icon}
						{@render action.icon()}
					{/if}
					{action.label}
				</DropdownMenuItem>
			{/each}
		{/if}
	</DropdownMenuContent>
</DropdownMenu>
