<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/tag-selector.tsx (Checkbox usage)
  //! and: dokploy/apps/dokploy/components/dashboard/settings/users/add-permissions.tsx (Checkbox pattern)

  Checkbox field with label, description, and error display.
  Visual parity: matches Dokploy's Checkbox usage pattern — same flex items-center
  gap-2 layout, same text-sm font-medium label, same text-xs text-muted-foreground
  description, same items-start alignment for long labels.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Checkbox } from "$lib/components/ui/checkbox";
	import type { Snippet } from "svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface CheckboxFieldProps {
		/** Field label text */
		label: string;
		/** Checked state (two-way bindable) */
		checked?: boolean;
		/** Error message to display */
		error?: string | null;
		/** Helper text below the checkbox */
		description?: string;
		/** Whether the field is disabled */
		disabled?: boolean;
		/** Whether the field is required */
		required?: boolean;
		/** Additional CSS class for the wrapper */
		class?: string;
		/** HTML id for the checkbox */
		id?: string;
		/** HTML name attribute */
		name?: string;
		/** Custom label content — when provided, overrides default label text */
		labelContent?: Snippet;
	}

	let {
		label,
		checked = $bindable(false),
		error = null,
		description,
		disabled = false,
		required = false,
		class: className = "",
		id,
		name,
		labelContent,
	}: CheckboxFieldProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	let fieldId = $derived(id ?? `field-${name ?? label.toLowerCase().replace(/\s+/g, "-")}`);
	let hasError = $derived(!!error);
</script>

<!--
  Visual parity: matches Dokploy's add-permissions.tsx checkbox layout exactly.
  <div class="flex items-center gap-2"> for horizontal label+checkbox
  <div class="space-y-1"> when description present → items-start for long labels
-->
<div class={cn("space-y-1", className)}>
	<!--
	  Visual parity: matches Dokploy's flex items-start gap-2 pattern
	  (items-start so long labels align with the checkbox top, not center).
	-->
	<div class="flex items-start gap-2">
		<Checkbox
			{id}
			bind:checked
			{disabled}
			aria-invalid={hasError || undefined}
			class={cn(
				"mt-0.5",
				hasError && "border-destructive",
			)}
		/>
		<div class="grid gap-0.5 leading-none">
			<label
				for={fieldId}
				class={cn(
					"text-sm font-medium leading-none peer-disabled:cursor-not-allowed peer-disabled:opacity-70 cursor-pointer",
					hasError && "text-destructive",
				)}
			>
				{#if labelContent}
					{@render labelContent()}
				{:else}
					{label}
					{#if required}
						<span class="text-destructive ml-0.5">*</span>
					{/if}
				{/if}
			</label>
			{#if description}
				<p class="text-xs text-muted-foreground">
					{description}
				</p>
			{/if}
		</div>
	</div>

	{#if hasError}
		<p class="text-sm font-medium text-destructive pl-6">
			{error}
		</p>
	{/if}
</div>
