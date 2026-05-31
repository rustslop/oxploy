<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/show-resources.tsx (form fields portion)

  Form fields for CPU and memory limits/reservations.
  Visual parity: matches Dokploy's resource form fields exactly — same
  grid w-full md:grid-cols-2 gap-4 layout, same Label with tooltip,
  same NumberInputWithSteps controls for each field.

  Props:
    cpuLimit          — CPU limit string value
    cpuReservation    — CPU reservation string value
    memoryLimit       — Memory limit string value
    memoryReservation — Memory reservation string value
    onCpuLimitChange  — callback when CPU limit changes
    onCpuReservationChange  — callback when CPU reservation changes
    onMemoryLimitChange     — callback when memory limit changes
    onMemoryReservationChange — callback when memory reservation changes
-->
<script lang="ts">
	import Info from "@lucide/svelte/icons/info";
	import { Label } from "$lib/components/ui/label";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import NumberInputWithSteps from "$lib/components/shared/NumberInputWithSteps.svelte";
	import { cpuConverter, memoryConverter } from "$lib/components/shared/number-input-utils";

	// ── Constants (matches Dokploy exactly) ──────────────────────────────

	const CPU_STEP = 0.25;
	const MEMORY_STEP_MB = 256;

	// ── Types ────────────────────────────────────────────────────────────

	export interface ResourceFormProps {
		/** CPU limit raw string value */
		cpuLimit?: string;
		/** CPU reservation raw string value */
		cpuReservation?: string;
		/** Memory limit raw string value */
		memoryLimit?: string;
		/** Memory reservation raw string value */
		memoryReservation?: string;
		/** Callback when CPU limit changes */
		onCpuLimitChange?: (value: string) => void;
		/** Callback when CPU reservation changes */
		onCpuReservationChange?: (value: string) => void;
		/** Callback when memory limit changes */
		onMemoryLimitChange?: (value: string) => void;
		/** Callback when memory reservation changes */
		onMemoryReservationChange?: (value: string) => void;
	}

	let {
		cpuLimit = "",
		cpuReservation = "",
		memoryLimit = "",
		memoryReservation = "",
		onCpuLimitChange,
		onCpuReservationChange,
		onMemoryLimitChange,
		onMemoryReservationChange,
	}: ResourceFormProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's resource form fields exactly.
  Grid w-full md:grid-cols-2 gap-4 for the 4 fields.
  Each field: Label with Info icon tooltip + NumberInputWithSteps.
  Tooltip delayDuration={0} matching Dokploy.
-->
<div class="grid w-full md:grid-cols-2 gap-4">
	<!-- Memory Limit -->
	<div class="space-y-2">
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="flex items-center gap-2" onclick={(e) => e.preventDefault()}>
			<Label>Memory Limit</Label>
			<TooltipProvider delayDuration={0}>
				<Tooltip>
					<TooltipTrigger>
						<Info class="h-4 w-4 text-muted-foreground" />
					</TooltipTrigger>
					<TooltipContent>
						<p>
							Memory hard limit in bytes. Example: 1GB =
							1073741824 bytes. Use +/- buttons to adjust by
							256 MB.
						</p>
					</TooltipContent>
				</Tooltip>
			</TooltipProvider>
		</div>
		<NumberInputWithSteps
			value={memoryLimit}
			onChange={(v: string) => onMemoryLimitChange?.(v)}
			placeholder="1073741824 (1GB in bytes)"
			step={MEMORY_STEP_MB}
			converter={memoryConverter}
		/>
	</div>

	<!-- Memory Reservation -->
	<div class="space-y-2">
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="flex items-center gap-2" onclick={(e) => e.preventDefault()}>
			<Label>Memory Reservation</Label>
			<TooltipProvider delayDuration={0}>
				<Tooltip>
					<TooltipTrigger>
						<Info class="h-4 w-4 text-muted-foreground" />
					</TooltipTrigger>
					<TooltipContent>
						<p>
							Memory soft limit in bytes. Example: 256MB =
							268435456 bytes. Use +/- buttons to adjust by 256
							MB.
						</p>
					</TooltipContent>
				</Tooltip>
			</TooltipProvider>
		</div>
		<NumberInputWithSteps
			value={memoryReservation}
			onChange={(v: string) => onMemoryReservationChange?.(v)}
			placeholder="268435456 (256MB in bytes)"
			step={MEMORY_STEP_MB}
			converter={memoryConverter}
		/>
	</div>

	<!-- CPU Limit -->
	<div class="space-y-2">
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="flex items-center gap-2" onclick={(e) => e.preventDefault()}>
			<Label>CPU Limit</Label>
			<TooltipProvider delayDuration={0}>
				<Tooltip>
					<TooltipTrigger>
						<Info class="h-4 w-4 text-muted-foreground" />
					</TooltipTrigger>
					<TooltipContent>
						<p>
							CPU quota in units of 10^-9 CPUs. Example: 2
							CPUs = 2000000000. Use +/- buttons to adjust by
							0.25 CPU.
						</p>
					</TooltipContent>
				</Tooltip>
			</TooltipProvider>
		</div>
		<NumberInputWithSteps
			value={cpuLimit}
			onChange={(v: string) => onCpuLimitChange?.(v)}
			placeholder="2000000000 (2 CPUs)"
			step={CPU_STEP}
			converter={cpuConverter}
		/>
	</div>

	<!-- CPU Reservation -->
	<div class="space-y-2">
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="flex items-center gap-2" onclick={(e) => e.preventDefault()}>
			<Label>CPU Reservation</Label>
			<TooltipProvider delayDuration={0}>
				<Tooltip>
					<TooltipTrigger>
						<Info class="h-4 w-4 text-muted-foreground" />
					</TooltipTrigger>
					<TooltipContent>
						<p>
							CPU shares (relative weight). Example: 1 CPU =
							1000000000. Use +/- buttons to adjust by 0.25
							CPU.
						</p>
					</TooltipContent>
				</Tooltip>
			</TooltipProvider>
		</div>
		<NumberInputWithSteps
			value={cpuReservation}
			onChange={(v: string) => onCpuReservationChange?.(v)}
			placeholder="1000000000 (1 CPU)"
			step={CPU_STEP}
			converter={cpuConverter}
		/>
	</div>
</div>
