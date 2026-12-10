<script lang="ts">
	import type { House } from "lucide-svelte";

	// A value read at a glance: its label above it and a line under it. A page shows numbers as
	// these tiles and lists as tables, and adds no chart (P17).
	let {
		label,
		value,
		icon,
		detail,
	}: {
		label: string;
		/** The value; `null`, `undefined` and an empty text are shown as an em dash. */
		value: string | number | null | undefined;
		icon?: typeof House;
		/** A line under the value. */
		detail?: string | null;
	} = $props();
</script>

<div class="flex min-h-[110px] flex-col justify-between gap-2 rounded-xl border bg-background p-4">
	<span class="flex items-center gap-2 text-xs uppercase tracking-wider text-muted-foreground">
		{#if icon}
			{@const Icon = icon}
			<Icon class="size-4" />
		{/if}
		{label}
	</span>
	<span class="flex flex-col gap-1">
		<span class="text-2xl font-semibold tracking-tight">{value === null || value === undefined || value === "" ? "—" : value}</span>
		{#if detail}
			<span class="text-xs text-muted-foreground">{detail}</span>
		{/if}
	</span>
</div>
