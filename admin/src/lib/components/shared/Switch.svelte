<script lang="ts">
	// One switch of a setting, with the sentence that says what it does. The change is the caller's.
	let {
		label,
		description = "",
		on,
		disabled = false,
		onchange,
	}: {
		label: string;
		/** A line under the label. */
		description?: string;
		on: boolean;
		disabled?: boolean;
		onchange: (value: boolean) => void;
	} = $props();
</script>

<div class="flex items-start justify-between gap-4 rounded-xl border p-4">
	<div class="flex flex-col">
		<span class="text-sm font-medium">{label}</span>
		{#if description}
			<span class="mt-0.5 text-xs text-muted-foreground">{description}</span>
		{/if}
	</div>
	<button
		type="button"
		role="switch"
		aria-checked={on}
		aria-label={label}
		{disabled}
		class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors {on ? 'bg-primary' : 'bg-input'}"
		onclick={() => onchange(!on)}
	>
		<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg transition-transform {on ? 'translate-x-4' : 'translate-x-0'}"></span>
	</button>
</div>
