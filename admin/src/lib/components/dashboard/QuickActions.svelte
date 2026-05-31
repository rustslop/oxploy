<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (Button row pattern)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (HandleProject button)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/handle-servers.tsx (add server pattern)
  //!
  //! Row of quick action buttons for the dashboard: New Project, Deploy, Add Server.
  //! Visual parity: matches Dokploy's button layout exactly —
  //!   same "flex flex-wrap gap-2" horizontal row layout,
  //!   same Button variant="secondary" with icon "size-4" + label pattern,
  //!   same shadcn Button component usage as Dokploy's home and project pages.
  //! Each action button uses the ActionButton sub-component for consistency.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import ActionButton from "./ActionButton.svelte";
	import Plus from "@lucide/svelte/icons/plus";
	import Rocket from "@lucide/svelte/icons/rocket";
	import ServerIcon from "@lucide/svelte/icons/server";
	import type { Snippet } from "svelte";

	// -- Types ----------------------------------------------------------------

	export interface QuickAction {
		/** Unique identifier for the action */
		id: string;
		/** Icon component to display */
		icon?: import("svelte").Component;
		/** Button label text */
		label: string;
		/** Button variant */
		variant?: "default" | "secondary" | "outline" | "ghost" | "destructive" | "link";
		/** Whether the action is disabled */
		disabled?: boolean;
		/** Click handler for the action */
		onclick?: (e: MouseEvent) => void;
	}

	export interface QuickActionsProps {
		/** Array of quick action configurations */
		actions?: QuickAction[];
		/** Additional CSS class for the container */
		class?: string;
		/** Custom content snippet (replaces default action buttons) */
		children?: Snippet;
	}

	let {
		actions,
		class: className,
		children,
	}: QuickActionsProps = $props();

	// -- Default actions (matching Dokploy's dashboard quick actions) --------

	const defaultActions: QuickAction[] = [
		{
			id: "new-project",
			icon: Plus,
			label: "New Project",
			variant: "default",
		},
		{
			id: "deploy",
			icon: Rocket,
			label: "Deploy",
			variant: "secondary",
		},
		{
			id: "add-server",
			icon: ServerIcon,
			label: "Add Server",
			variant: "secondary",
		},
	];

	let resolvedActions = $derived(actions ?? defaultActions);
</script>

<!--
  Visual parity: matches Dokploy's button row layout exactly.
  Home page uses: <Button variant="secondary" className="w-fit"> with ArrowRight icon.
  Projects page uses: <Button><PlusIcon className="h-4 w-4" />Create Project</Button>
  Settings/servers uses: same Button pattern for adding servers.
  Container: "flex flex-wrap items-center gap-2" for horizontal button row.
-->
<div class={cn("flex flex-wrap items-center gap-2", className)}>
	{#if children}
		{@render children()}
	{:else}
		{#each resolvedActions as action (action.id)}
			<ActionButton
				icon={action.icon}
				label={action.label}
				variant={action.variant}
				disabled={action.disabled}
				onclick={action.onclick}
			/>
		{/each}
	{/if}
</div>
