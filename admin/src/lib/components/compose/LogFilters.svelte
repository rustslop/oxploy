<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/logs/
  //!   line-count-filter.tsx, since-logs-filter.tsx, status-logs-filter.tsx
  //!   plus dokploy/apps/dokploy/components/dashboard/compose/logs/show.tsx
  //!   service selector pattern

  Combined log filter bar for compose services with service selector,
  line count, time range, log type, and search. Extends the application
  LogFilters pattern with a service/container selector dropdown.

  Visual parity: matches Dokploy's filter bar exactly — same Popover + Button
  + Badge pattern, same separator, same command-like list with check icons,
  same Switch for timestamps, same Input for search, plus an additional
  service selector matching the compose container Select pattern from
  ShowDockerLogsCompose.

  Props:
    services — list of available services/containers to select from
    selectedService — currently selected service/container ID
    onServiceChange — callback when selected service changes
    lines — current line count limit
    onLinesChange — callback when line count changes
    since — current time filter
    onSinceChange — callback when time filter changes
    showTimestamp — whether timestamps are shown
    onShowTimestampChange — callback for timestamp toggle
    typeFilter — array of selected log type values (empty = all)
    onTypeFilterChange — callback for type filter changes
    search — current search string
    onSearchChange — callback for search input changes

  Events: none (uses callbacks)
-->
<script lang="ts">
	import Check from "@lucide/svelte/icons/check";
	import Hash from "@lucide/svelte/icons/hash";
	import Filter from "@lucide/svelte/icons/filter";
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button/index.js";
	import { Input } from "$lib/components/ui/input/index.js";
	import { Badge } from "$lib/components/ui/badge/index.js";
	import { Separator } from "$lib/components/ui/separator/index.js";
	import { Switch } from "$lib/components/ui/switch/index.js";
	import {
		Popover,
		PopoverContent,
		PopoverTrigger,
	} from "$lib/components/ui/popover/index.js";
	import {
		type TimeFilter,
		LINE_COUNT_OPTIONS,
		TIME_RANGES,
		LOG_PRIORITIES,
		CONTAINER_STATE_COLORS,
		getLogTypeVariant,
	} from "$lib/components/application/log-utils.js";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServiceOption {
		/** Container/service ID */
		id: string;
		/** Display name */
		name: string;
		/** Container state (running, exited, etc.) */
		state: string;
		/** Optional status text */
		status?: string;
	}

	export interface ComposeLogFiltersProps {
		/** Available services/containers to select from */
		services: ServiceOption[];
		/** Currently selected service/container ID */
		selectedService: string;
		/** Callback when selected service changes */
		onServiceChange: (serviceId: string) => void;
		/** Current line count limit */
		lines: number;
		/** Callback when line count changes */
		onLinesChange: (lines: number) => void;
		/** Current time filter value */
		since: TimeFilter;
		/** Callback when time filter changes */
		onSinceChange: (value: TimeFilter) => void;
		/** Whether timestamps are shown */
		showTimestamp: boolean;
		/** Callback for timestamp toggle */
		onShowTimestampChange: (show: boolean) => void;
		/** Selected log type filter values (empty = all) */
		typeFilter: string[];
		/** Callback for type filter changes */
		onTypeFilterChange: (values: string[]) => void;
		/** Current search term */
		search: string;
		/** Callback for search input changes */
		onSearchChange: (value: string) => void;
	}

	let {
		services,
		selectedService,
		onServiceChange,
		lines,
		onLinesChange,
		since,
		onSinceChange,
		showTimestamp,
		onShowTimestampChange,
		typeFilter,
		onTypeFilterChange,
		search,
		onSearchChange,
	}: ComposeLogFiltersProps = $props();

	// ── Service selector state ───────────────────────────────────────────

	let selectedServiceName = $derived(
		services.find((s) => s.id === selectedService)?.name ?? "Select service",
	);

	// ── Line count filter state ──────────────────────────────────────────

	let lineCountOpen = $state(false);
	let lineCountInput = $state("");

	let isPresetLineCount = $derived(
		LINE_COUNT_OPTIONS.some((opt) => opt.value === lines),
	);

	let lineCountDisplay = $derived(
		isPresetLineCount
			? LINE_COUNT_OPTIONS.find((opt) => opt.value === lines)?.label
			: `${lines} lines`,
	);

	function handleLineCountSelect(label: string) {
		const preset = LINE_COUNT_OPTIONS.find((opt) => opt.label === label);
		if (preset) {
			if (preset.value !== lines) onLinesChange(preset.value);
			lineCountInput = "";
			lineCountOpen = false;
			return;
		}
		const numValue = Number.parseInt(label);
		if (!Number.isNaN(numValue) && numValue > 0 && numValue !== lines) {
			onLinesChange(numValue);
			lineCountInput = "";
			lineCountOpen = false;
		}
	}

	// ── Time range filter state ──────────────────────────────────────────

	let selectedTimeLabel = $derived(
		TIME_RANGES.find((r) => r.value === since)?.label ?? "Select time range",
	);

	// ── Type filter state ────────────────────────────────────────────────

	let allTypesSelected = $derived(typeFilter.length === 0);

	function getSelectedBadges(): string {
		if (allTypesSelected) return "All";
		const selected = LOG_PRIORITIES.find((opt) =>
			typeFilter.includes(opt.value),
		);
		if (!selected) return "All";
		let text = selected.label;
		if (typeFilter.length > 1) {
			text += ` +${typeFilter.length - 1}`;
		}
		return text;
	}

	let typeFilterDisplay = $derived(getSelectedBadges());

	let typeFilterVariant = $derived(
		allTypesSelected
			? ("blank" as const)
			: getLogTypeVariant(
					LOG_PRIORITIES.find((opt) => typeFilter.includes(opt.value))?.value ??
						"",
				),
	);

	function toggleTypeFilter(value: string) {
		const newValues = new Set(typeFilter);
		if (newValues.has(value)) {
			newValues.delete(value);
		} else {
			newValues.add(value);
		}
		onTypeFilterChange(Array.from(newValues));
	}

	// ── Helpers ──────────────────────────────────────────────────────────

	function getServiceBadgeVariant(state: string): "green" | "red" | "blue" | "blank" {
		const color = CONTAINER_STATE_COLORS[state];
		if (color === "green") return "green";
		if (color === "red") return "red";
		if (color === "blue") return "blue";
		return "blank";
	}

	// ── Search ───────────────────────────────────────────────────────────

	function handleSearchInput(e: Event) {
		const target = e.target as HTMLInputElement;
		onSearchChange(target.value || "");
	}
</script>

<!--
  Visual parity: matches Dokploy's filter bar exactly.
  Same flex-wrap gap-4 layout for filters, same Button + Separator + Badge
  pattern in Popover triggers, same Command-like list with check indicators.
  Adds a service selector Popover matching the compose container Select.
-->
<div class="flex flex-wrap justify-between items-start sm:items-center gap-4">
	<div class="flex flex-wrap gap-4">
		<!-- Service Selector -->
		<Popover>
			<PopoverTrigger>
				<Button
					variant="outline"
					size="sm"
					class="h-9 bg-input text-sm placeholder-gray-400 w-full sm:w-auto"
				>
					<Filter class="size-4 mr-2" />
					Service
					<Separator orientation="vertical" class="mx-2 h-4" />
					<div class="space-x-1 flex">
						<Badge variant="blank" class="rounded-sm px-1 font-normal">
							{selectedServiceName}
						</Badge>
					</div>
				</Button>
			</PopoverTrigger>
			<PopoverContent class="w-[280px] p-0" align="start">
				<div class="px-2 py-1.5">
					{#each services as service (service.id)}
						{@const isSelected = selectedService === service.id}
						<button
							type="button"
							class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none w-full hover:bg-accent hover:text-accent-foreground gap-2"
							onclick={() => onServiceChange(service.id)}
						>
							<div
								class={cn(
									"flex h-4 w-4 items-center justify-center rounded-sm border border-primary mr-1",
									isSelected
										? "bg-primary text-primary-foreground"
										: "opacity-50 [&_svg]:invisible",
								)}
							>
								<Check class="h-4 w-4" />
							</div>
							<span class="truncate">{service.name}</span>
							<Badge variant={getServiceBadgeVariant(service.state)} class="ml-auto text-[10px]">
								{service.state}
							</Badge>
						</button>
					{/each}
				</div>
			</PopoverContent>
		</Popover>

		<!-- Line Count Filter -->
		<Popover bind:open={lineCountOpen}>
			<PopoverTrigger>
				<Button
					variant="outline"
					size="sm"
					class="h-9 bg-input text-sm placeholder-gray-400 w-full sm:w-auto"
				>
					Limit to
					<Separator orientation="vertical" class="mx-2 h-4" />
					<div class="space-x-1 flex">
						<Badge variant="blank" class="rounded-sm px-1 font-normal">
							{lineCountDisplay}
						</Badge>
					</div>
				</Button>
			</PopoverTrigger>
			<PopoverContent class="w-[200px] p-0" align="start">
				<div class="overflow-hidden rounded-md bg-popover text-popover-foreground">
					<div class="flex items-center border-b px-3">
						<Hash class="mr-2 h-4 w-4 shrink-0 opacity-50" />
						<input
							type="text"
							placeholder="Number of lines"
							value={lineCountInput}
							oninput={(e) => {
								lineCountInput = (e.target as HTMLInputElement).value;
							}}
							onkeydown={(e) => {
								if (e.key === "Enter") {
									e.preventDefault();
									const num = Number.parseInt(
										lineCountInput.replace(/[^0-9]/g, ""),
									);
									if (!Number.isNaN(num) && num > 0 && num !== lines) {
										handleLineCountSelect(lineCountInput);
									}
								}
							}}
							class="flex h-9 w-full rounded-md bg-transparent py-3 text-sm outline-none placeholder:text-muted-foreground disabled:cursor-not-allowed disabled:opacity-50"
						/>
					</div>
					<div class="max-h-[300px] overflow-y-auto overflow-x-hidden px-2 py-1.5">
						{#each LINE_COUNT_OPTIONS as option}
							{@const isSelected = lines === option.value}
							<button
								type="button"
								class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none w-full hover:bg-accent hover:text-accent-foreground"
								onclick={() => handleLineCountSelect(option.label)}
							>
								<div
									class={cn(
										"flex h-4 w-4 items-center justify-center rounded-sm border border-primary mr-2",
										isSelected
											? "bg-primary text-primary-foreground"
											: "opacity-50 [&_svg]:invisible",
									)}
								>
									<Check class="h-4 w-4" />
								</div>
								<span>{option.label}</span>
							</button>
						{/each}
					</div>
				</div>
			</PopoverContent>
		</Popover>

		<!-- Time Range Filter -->
		<Popover>
			<PopoverTrigger>
				<Button
					variant="outline"
					size="sm"
					class="h-9 bg-input text-sm placeholder-gray-400 w-full sm:w-auto"
				>
					Time range
					<Separator orientation="vertical" class="mx-2 h-4" />
					<div class="space-x-1 flex">
						<Badge variant="blank" class="rounded-sm px-1 font-normal">
							{selectedTimeLabel}
						</Badge>
					</div>
				</Button>
			</PopoverTrigger>
			<PopoverContent class="w-[200px] p-0" align="start">
				<div class="px-2 py-1.5">
					{#each TIME_RANGES as range}
						{@const isSelected = since === range.value}
						<button
							type="button"
							class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none w-full hover:bg-accent hover:text-accent-foreground"
							onclick={() => {
								if (!isSelected) onSinceChange(range.value);
							}}
						>
							<div
								class={cn(
									"mr-2 flex h-4 w-4 items-center rounded-sm border border-primary",
									isSelected
										? "bg-primary text-primary-foreground"
										: "opacity-50 [&_svg]:invisible",
								)}
							>
								<Check class="h-4 w-4" />
							</div>
							<span class="text-sm">{range.label}</span>
						</button>
					{/each}
				</div>
				<Separator class="my-2" />
				<div class="p-2 flex items-center justify-between">
					<span class="text-sm">Show timestamps</span>
					<Switch
						checked={showTimestamp}
						onCheckedChange={onShowTimestampChange}
					/>
				</div>
			</PopoverContent>
		</Popover>

		<!-- Log Type Filter -->
		<Popover>
			<PopoverTrigger>
				<Button
					variant="outline"
					size="sm"
					class="h-9 bg-input text-sm placeholder-gray-400 w-full sm:w-auto"
				>
					Log type
					<Separator orientation="vertical" class="mx-2 h-4" />
					<div class="space-x-1 flex">
						<Badge variant={typeFilterVariant} class="rounded-sm px-1 font-normal">
							{typeFilterDisplay}
						</Badge>
					</div>
				</Button>
			</PopoverTrigger>
			<PopoverContent class="w-[200px] p-0" align="start">
				<div class="px-2 py-1.5">
					<!-- All option -->
					<button
						type="button"
						class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none w-full hover:bg-accent hover:text-accent-foreground"
						onclick={() => onTypeFilterChange([])}
					>
						<div
							class={cn(
								"mr-2 flex h-4 w-4 items-center rounded-sm border border-primary",
								allTypesSelected
									? "bg-primary text-primary-foreground"
									: "opacity-50 [&_svg]:invisible",
							)}
						>
							<Check class="h-4 w-4" />
						</div>
						<Badge variant="blank">All</Badge>
					</button>
					<!-- Individual type options -->
					{#each LOG_PRIORITIES as option}
						{@const isSelected = typeFilter.includes(option.value)}
						<button
							type="button"
							class="relative flex cursor-default select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none w-full hover:bg-accent hover:text-accent-foreground"
							onclick={() => toggleTypeFilter(option.value)}
						>
							<div
								class={cn(
									"mr-2 flex h-4 w-4 items-center rounded-sm border border-primary",
									isSelected
										? "bg-primary text-primary-foreground"
										: "opacity-50 [&_svg]:invisible",
								)}
							>
								<Check class="h-4 w-4" />
							</div>
							<Badge variant={getLogTypeVariant(option.value)}>
								{option.label}
							</Badge>
						</button>
					{/each}
				</div>
			</PopoverContent>
		</Popover>

		<!-- Search Input -->
		<Input
			type="search"
			placeholder="Search logs..."
			value={search}
			oninput={handleSearchInput}
			class="inline-flex h-9 text-sm placeholder-gray-400 w-full sm:w-auto"
		/>
	</div>
</div>
