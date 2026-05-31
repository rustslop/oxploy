<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/tag-selector.tsx (Command-based select)
  //! and: dokploy/apps/dokploy/components/dashboard/settings/cluster/registry/handle-registry.tsx (Select usage)
  //! and: dokploy/apps/dokploy/components/shared/advance-breadcrumb.tsx (searchable popover)

  Select dropdown with search filtering, optional label, and error display.
  Visual parity: matches Dokploy's Select usage pattern — same SelectTrigger
  styling, same SelectContent placement, same search via CommandInput pattern
  for large option lists, same FormLabel + FormMessage error pattern.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Label } from "$lib/components/ui/label";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import {
		CommandRoot,
		CommandEmpty,
		CommandGroup,
		CommandInput,
		CommandItem,
		CommandList,
	} from "$lib/components/ui/command";
	import {
		Popover,
		PopoverContent,
		PopoverTrigger,
	} from "$lib/components/ui/popover";
	import { Button } from "$lib/components/ui/button";
	import Check from "@lucide/svelte/icons/check";
	import ChevronsUpDown from "@lucide/svelte/icons/chevrons-up-down";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface SelectOption {
		/** Unique value for the option */
		value: string;
		/** Display label */
		label: string;
		/** Whether the option is disabled */
		disabled?: boolean;
		/** Group name for grouping options */
		group?: string;
	}

	interface OptionRendererProps {
		option: SelectOption;
		isSelected: boolean;
	}

	export interface SelectFieldProps {
		/** Field label text */
		label?: string;
		/** Field name */
		name?: string;
		/** Selectable options */
		options: SelectOption[];
		/** Currently selected value (two-way bindable) */
		value?: string;
		/** Placeholder text when nothing is selected */
		placeholder?: string;
		/** Error message to display */
		error?: string | null;
		/** Helper text below the select */
		description?: string;
		/** Whether the field is disabled */
		disabled?: boolean;
		/** Whether the field is required */
		required?: boolean;
		/** Additional CSS class for the wrapper */
		class?: string;
		/** HTML id for the select */
		id?: string;
		/** Enable search filtering (uses Command-based popover for large lists) */
		searchable?: boolean;
		/** Search input placeholder (only when searchable=true) */
		searchPlaceholder?: string;
		/** Empty state text when no options match search */
		emptyText?: string;
		/** Custom option renderer — when provided, overrides default option display */
		optionRenderer?: Snippet<[OptionRendererProps]>;
	}

	let {
		label,
		name,
		options,
		value = $bindable(""),
		placeholder = "Select an option...",
		error = null,
		description,
		disabled = false,
		required = false,
		class: className = "",
		id,
		searchable = false,
		searchPlaceholder = "Search...",
		emptyText = "No options found.",
		optionRenderer,
	}: SelectFieldProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let open = $state(false);
	let search = $state("");

	// ── Derived ──────────────────────────────────────────────────────────

	let fieldId = $derived(id ?? `field-${name ?? (label ?? "").toLowerCase().replace(/\s+/g, "-")}`);
	let hasError = $derived(!!error);

	let filteredOptions = $derived(
		searchable
			? options.filter((opt) =>
					opt.label.toLowerCase().includes(search.toLowerCase()) ||
					opt.value.toLowerCase().includes(search.toLowerCase()),
				)
			: options,
	);

	let selectedLabel = $derived(
		options.find((opt) => opt.value === value)?.label ?? "",
	);

	function handleSelect(selectedValue: string) {
		value = selectedValue;
		open = false;
		search = "";
	}

	// Handle bits-ui Select value change (works around string[] vs string type mismatch)
	function handleSelectValueChange(newValue: string | string[]) {
		if (typeof newValue === "string") {
			value = newValue;
		} else if (Array.isArray(newValue) && newValue.length > 0) {
			value = newValue[0];
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's form field structure:
  <FormItem> → space-y-2 wrapper
  <FormLabel> → text-sm font-medium
  <SelectTrigger> → w-full rounded-lg border
  <FormMessage> → text-sm text-destructive
-->
<div class={cn("space-y-2", className)}>
	{#if label}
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
	{/if}

	{#if searchable}
		<!--
		  Visual parity: matches Dokploy's advance-breadcrumb and tag-selector
		  pattern — Popover + Command with search input, same trigger button styling.
		-->
		<Popover bind:open>
			<PopoverTrigger>
				<Button
					variant="outline"
					aria-expanded={open}
					class={cn(
						"w-full justify-between min-h-8 h-auto bg-input font-normal",
						hasError && "border-destructive focus-visible:ring-destructive/30",
						disabled && "cursor-not-allowed opacity-50",
					)}
					{disabled}
					{id}
				>
					{#if value && selectedLabel}
						<span class="truncate">{selectedLabel}</span>
					{:else}
						<span class="text-muted-foreground">{placeholder}</span>
					{/if}
					<ChevronsUpDown class="ml-2 h-4 w-4 shrink-0 opacity-50" />
				</Button>
			</PopoverTrigger>
			<PopoverContent class="w-full p-0" align="start">
				<CommandRoot>
					<CommandInput
						placeholder={searchPlaceholder}
						bind:value={search}
						class="focus-visible:ring-0"
					/>
					<CommandList>
						<CommandEmpty>{emptyText}</CommandEmpty>
						<CommandGroup>
							{#each filteredOptions as option (option.value)}
								{@const isSelected = value === option.value}
								<CommandItem
									onclick={() => handleSelect(option.value)}
									class="cursor-pointer"
									disabled={option.disabled}
								>
									{#if optionRenderer}
										{@render optionRenderer({ option, isSelected })}
									{:else}
										<span class="flex-1">{option.label}</span>
									{/if}
									<Check
										class={cn(
											"ml-auto h-4 w-4",
											isSelected ? "opacity-100" : "opacity-0",
										)}
									/>
								</CommandItem>
							{/each}
						</CommandGroup>
					</CommandList>
				</CommandRoot>
			</PopoverContent>
		</Popover>
	{:else}
		<!--
		  Visual parity: matches Dokploy's basic Select pattern from
		  handle-registry.tsx — SelectTrigger > SelectContent > SelectItem
		  Note: The value/onValueChange type mismatch is a pre-existing issue
		  from bits-ui's API (same as SortDropdown and DataTablePagination).
		-->
		<Select
			{disabled}
			value={value}
			onValueChange={handleSelectValueChange}
		>
			<SelectTrigger
				class={cn(
					hasError && "border-destructive focus-visible:ring-destructive/30",
				)}
			>
				<SelectValue {placeholder} />
			</SelectTrigger>
			<SelectContent>
				{#each options as option (option.value)}
					<SelectItem
						value={option.value}
						disabled={option.disabled}
					>
						{option.label}
					</SelectItem>
				{/each}
			</SelectContent>
		</Select>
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
