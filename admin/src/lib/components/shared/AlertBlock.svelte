<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/alert-block.tsx

  Alert block component for displaying info, success, warning, and error messages.
  Visual parity: matches Dokploy's alert-block exactly — same flex layout,
  same color classes, same icon placement.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import Info from "@lucide/svelte/icons/info";
	import CircleCheck from "@lucide/svelte/icons/circle-check";
	import CircleAlert from "@lucide/svelte/icons/circle-alert";
	import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
	import type { Snippet } from "svelte";
	import type { Component } from "svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface AlertBlockProps {
		/** Alert type determines color and icon */
		type?: "info" | "success" | "warning" | "error";
		/** Custom icon override */
		icon?: Snippet;
		/** Additional CSS class */
		class?: string;
		/** Alert content */
		children: Snippet;
	}

	let {
		type = "info",
		icon,
		class: className = "",
		children,
	}: AlertBlockProps = $props();

	// ── Icon and class maps (matches Dokploy exactly) ────────────────────

	type IconConfig = {
		className: string;
		icon: Component;
	};

	const iconMap: Record<string, IconConfig> = {
		info: {
			className: "bg-blue-50 dark:bg-blue-950 text-blue-600 dark:text-blue-400",
			icon: Info,
		},
		success: {
			className: "bg-green-50 dark:bg-green-950 text-green-600 dark:text-green-400",
			icon: CircleCheck,
		},
		warning: {
			className: "bg-orange-50 dark:bg-orange-950 text-orange-600 dark:text-orange-400",
			icon: CircleAlert,
		},
		error: {
			className: "bg-red-50 dark:bg-red-950 text-red-600 dark:text-red-400",
			icon: TriangleAlert,
		},
	};

	let config = $derived(iconMap[type] ?? iconMap.info);
</script>

<!-- Matches Dokploy alert-block exactly: same flex layout, padding, icon placement -->
<div
	class={cn(
		"flex items-start flex-row gap-4 rounded-lg p-2",
		config.className,
		className,
	)}
>
	<div class="flex-shrink-0 mt-0.5">
		{#if icon}
			{@render icon()}
		{:else}
			{@const Icon = config.icon}
			<Icon class="text-current" />
		{/if}
	</div>
	<div class="flex-1 min-w-0">
		<span class="text-sm text-current break-words overflow-wrap-anywhere whitespace-pre-wrap">
			{@render children()}
		</span>
	</div>
</div>
