<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/project/environment-variables.tsx (dynamic row pattern)
  //! and: dokploy/apps/dokploy/components/dashboard/docker/upload/upload-file-modal.tsx (array add/remove)

  Dynamic array of inputs with add/remove functionality.
  Visual parity: matches Dokploy's dynamic form patterns — same grid layout
  for input rows, same Button variant="ghost" size="icon" for remove buttons,
  same Plus/Trash2 icon usage, same rounded-xl border for the container,
  same flex items-end gap-2 for the add row.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Label } from "$lib/components/ui/label";
	import { Input } from "$lib/components/ui/input";
	import { Button } from "$lib/components/ui/button";
	import {
		Plus,
		Trash2,
		GripVertical,
	} from "lucide-svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ArrayFieldItem {
		/** Unique key for the item */
		id: string;
		/** Item value */
		value: string;
	}

	interface ArrayFieldItemRendererProps {
		item: ArrayFieldItem;
		index: number;
		items: ArrayFieldItem[];
	}

	export interface ArrayFieldProps {
		/** Field label */
		label?: string;
		/** Field name */
		name?: string;
		/** Array of items (two-way bindable) */
		items?: ArrayFieldItem[];
		/** Placeholder for new item input */
		placeholder?: string;
		/** Add button label */
		addLabel?: string;
		/** Error message to display */
		error?: string | null;
		/** Helper text below the array */
		description?: string;
		/** Whether the field is disabled */
		disabled?: boolean;
		/** Whether the field is read-only */
		readonly?: boolean;
		/** Whether the field is required */
		required?: boolean;
		/** Additional CSS class for the wrapper */
		class?: string;
		/** HTML id */
		id?: string;
		/** Maximum number of items */
		maxItems?: number;
		/** Whether to show drag handles (visual only, no DnD logic included) */
		showDragHandles?: boolean;
		/** Custom item renderer — overrides default input row */
		itemRenderer?: Snippet<[ArrayFieldItemRendererProps]>;
		/** Called to validate a new item before adding. Return error string or null. */
		validate?: (value: string) => string | null;
		/** Key prefix for generating unique IDs */
		keyPrefix?: string;
	}

	let {
		label,
		name,
		items = $bindable([]),
		placeholder = "Enter a value...",
		addLabel = "Add",
		error = null,
		description,
		disabled = false,
		readonly = false,
		required = false,
		class: className = "",
		id,
		maxItems,
		showDragHandles = false,
		itemRenderer,
		validate,
		keyPrefix = "item",
	}: ArrayFieldProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let newItemValue = $state("");
	let newItemError = $state<string | null>(null);
	let nextId = $state(1);

	// ── Derived ──────────────────────────────────────────────────────────

	let fieldId = $derived(id ?? `field-${name ?? (label ?? "").toLowerCase().replace(/\s+/g, "-")}`);
	let hasError = $derived(!!error);
	let canAdd = $derived(
		!disabled &&
		!readonly &&
		newItemValue.trim() !== "" &&
		(maxItems === undefined || items.length < maxItems),
	);

	// ── Actions ──────────────────────────────────────────────────────────

	function addItem() {
		if (!canAdd) return;

		const trimmed = newItemValue.trim();

		// Run validation if provided
		if (validate) {
			const validationError = validate(trimmed);
			if (validationError) {
				newItemError = validationError;
				return;
			}
		}

		// Check for duplicates
		if (items.some((item) => item.value === trimmed)) {
			newItemError = "This value already exists.";
			return;
		}

		newItemError = null;
		items = [
			...items,
			{ id: `${keyPrefix}-${nextId++}`, value: trimmed },
		];
		newItemValue = "";
	}

	function removeItem(itemId: string) {
		if (disabled || readonly) return;
		items = items.filter((item) => item.id !== itemId);
	}

	function updateItem(itemId: string, newValue: string) {
		if (disabled || readonly) return;
		items = items.map((item) =>
			item.id === itemId ? { ...item, value: newValue } : item,
		);
	}

	function handleAddKeydown(e: KeyboardEvent) {
		if (e.key === "Enter") {
			e.preventDefault();
			addItem();
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's form field structure.
  <FormItem> → space-y-2 wrapper
  <FormLabel> → text-sm font-medium
  Array rows → rounded-xl border, flex items-center gap-2 per row
  Remove buttons → Button variant="ghost" size="icon" with Trash2 icon
-->
<div class={cn("space-y-2", className)}>
	{#if label}
		<Label
			for={`${fieldId}-new`}
			class={cn(
				"text-sm font-medium leading-none peer-disabled:cursor-not-allowed peer-disabled:opacity-70",
				hasError && "text-destructive",
			)}
		>
			{label}
			{#if required && items.length === 0}
				<span class="text-destructive ml-0.5">*</span>
			{/if}
		</Label>
	{/if}

	{#if description}
		<p class="text-sm text-muted-foreground">
			{description}
		</p>
	{/if}

	<!-- Item list (matches Dokploy's dynamic row pattern) -->
	{#if items.length > 0}
		<div class="rounded-xl border overflow-auto">
			<div class="divide-y">
				{#each items as item, index (item.id)}
					{#if itemRenderer}
						{@render itemRenderer({ item, index, items })}
					{:else}
						<!--
						  Visual parity: matches Dokploy's environment-variables.tsx table row pattern —
						  flex items-center gap-2, same Input styling, same ghost icon buttons.
						-->
						<div class="flex items-center gap-2 px-3 py-2 hover:bg-muted/40 transition-colors">
							{#if showDragHandles}
								<GripVertical class="size-4 text-muted-foreground shrink-0 cursor-grab" />
							{/if}
							<Input
								value={item.value}
								onchange={(e) => {
									const target = e.target as HTMLInputElement;
									updateItem(item.id, target.value);
								}}
								{disabled}
								{readonly}
								class="font-mono text-sm h-8 border-0 shadow-none focus-visible:ring-0"
								placeholder="Value"
							/>
							<Button
								variant="ghost"
								size="icon"
								class="size-8 shrink-0"
								onclick={() => removeItem(item.id)}
								disabled={disabled || readonly}
								title="Remove"
							>
								<Trash2 class="size-4 text-destructive" />
							</Button>
						</div>
					{/if}
				{/each}
			</div>
		</div>
	{/if}

	<!-- Add new item row (matches Dokploy's flex items-end gap-2 pattern) -->
	{#if !readonly}
		<div class="flex items-end gap-2">
			<div class="flex-1">
				<Input
					id={`${fieldId}-new`}
					bind:value={newItemValue}
					{placeholder}
					{disabled}
					onkeydown={handleAddKeydown}
					class="font-mono text-sm"
					aria-invalid={!!newItemError || undefined}
				/>
			</div>
			<Button
				onclick={addItem}
				disabled={!canAdd}
				size="default"
			>
				<Plus class="size-4 mr-1" />
				{addLabel}
			</Button>
		</div>

		{#if newItemError}
			<p class="text-sm font-medium text-destructive">
				{newItemError}
			</p>
		{/if}

		{#if maxItems !== undefined}
			<p class="text-xs text-muted-foreground">
				{items.length} / {maxItems} items
			</p>
		{/if}
	{/if}

	{#if hasError}
		<p class="text-sm font-medium text-destructive">
			{error}
		</p>
	{/if}
</div>
