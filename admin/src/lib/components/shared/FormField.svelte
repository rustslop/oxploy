<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/form.tsx (FormItem, FormLabel, FormMessage)
  //! and: dokploy/apps/dokploy/components/shared/update-database-password.tsx (FormField usage pattern)

  Reusable form field wrapper: label + input + description + error message.
  Visual parity: matches Dokploy's FormItem > FormLabel + FormControl + FormMessage
  structure exactly — same space-y-2 spacing, same text-sm font-medium label,
  same text-xs text-destructive error, same text-sm text-muted-foreground description.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Label } from "$lib/components/ui/label";
	import { Input } from "$lib/components/ui/input";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	interface FormFieldChildrenProps {
		/** The current field value */
		value: string;
		/** Error state flag */
		hasError: boolean;
		/** The field name */
		name: string | undefined;
		/** The field id */
		id: string;
	}

	export interface FormFieldProps {
		/** Field label text */
		label: string;
		/** Optional name attribute for the input */
		name?: string;
		/** Input type (default "text") */
		type?: string;
		/** Input placeholder */
		placeholder?: string;
		/** Current value (two-way bindable) */
		value?: string;
		/** Error message to display below the input */
		error?: string | null;
		/** Helper text displayed below the input */
		description?: string;
		/** Whether the field is disabled */
		disabled?: boolean;
		/** Whether the field is read-only */
		readonly?: boolean;
		/** Whether the field is required (adds asterisk to label) */
		required?: boolean;
		/** HTML autocomplete attribute */
		autocomplete?: "on" | "off" | "email" | "username" | "new-password" | "current-password" | "name" | "given-name" | "family-name" | "tel" | "url" | undefined;
		/** Additional CSS class for the wrapper div */
		class?: string;
		/** Additional CSS class for the input element */
		inputClass?: string;
		/** Custom input element — when provided, the default Input is not rendered */
		children?: Snippet<[FormFieldChildrenProps]>;
		/** HTML id for the input element */
		id?: string;
		/** Max length for the input */
		maxlength?: number;
	}

	let {
		label,
		name,
		type = "text",
		placeholder,
		value = $bindable(""),
		error = null,
		description,
		disabled = false,
		readonly = false,
		required = false,
		autocomplete,
		class: className = "",
		inputClass = "",
		children,
		id,
		maxlength,
	}: FormFieldProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	let fieldId = $derived(id ?? `field-${name ?? label.toLowerCase().replace(/\s+/g, "-")}`);
	let hasError = $derived(!!error);
</script>

<!--
  Visual parity: matches Dokploy's FormItem structure exactly.
  <FormItem> → space-y-2 wrapper
  <FormLabel> → text-sm font-medium leading-none
  <FormControl> → wraps the input
  <FormMessage> → text-sm font-medium text-destructive
-->
<div class={cn("space-y-2", className)}>
	<Label
		for={fieldId}
		class={cn(
			"text-sm font-medium leading-none peer-disabled:cursor-not-allowed peer-disabled:opacity-70",
			hasError && "text-destructive",
		)}
	>
		{label}
		{#if required}
			<span class="text-destructive ml-0.5">*</span>
		{/if}
	</Label>

	{#if children}
		{@render children({ value, hasError, name, id: fieldId })}
	{:else}
		<Input
			{id}
			{name}
			type={type as "text" | "password" | "email" | "number" | "url" | "search" | "tel" | undefined}
			{placeholder}
			{disabled}
			{readonly}
			{autocomplete}
			{maxlength}
			bind:value
			aria-invalid={hasError || undefined}
			class={cn(hasError && "border-destructive focus-visible:ring-destructive/30", inputClass)}
		/>
	{/if}

	{#if description && !hasError}
		<p class="text-sm text-muted-foreground">
			{description}
		</p>
	{/if}

	{#if hasError}
		<p class="text-sm font-medium text-destructive">
			{error}
		</p>
	{/if}
</div>
