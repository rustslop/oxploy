<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/setup-monitoring.tsx
  //! (Thresholds section — lines 524-556: CPU Threshold + Memory Threshold form fields)

  ThresholdForm provides input fields for configuring CPU and Memory alert thresholds.
  When a threshold is set to 0, the alert is disabled. Values represent percentages (0-100).

  Visual parity: matches Dokploy's threshold fields exactly — same NumberInput styling,
  same FormLabel, FormDescription, FormMessage layout, same percentage descriptions.

  Props:
    cpuThreshold     — current CPU threshold value (0 = disabled)
    memoryThreshold  — current memory threshold value (0 = disabled)
    onCpuChange      — callback when CPU threshold changes
    onMemoryChange   — callback when memory threshold changes
-->

<script lang="ts">
	import { cn } from "$lib/utils";
	import Cpu from "@lucide/svelte/icons/cpu";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import { Label } from "$lib/components/ui/label";
	import { Input } from "$lib/components/ui/input";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ThresholdFormProps {
		/** Current CPU threshold percentage (0 = disabled) */
		cpuThreshold: number;
		/** Current memory threshold percentage (0 = disabled) */
		memoryThreshold: number;
		/** Callback when CPU threshold changes */
		onCpuChange: (value: number) => void;
		/** Callback when memory threshold changes */
		onMemoryChange: (value: number) => void;
		/** Optional additional CSS class */
		class?: string;
	}

	let {
		cpuThreshold,
		memoryThreshold,
		onCpuChange,
		onMemoryChange,
		class: className,
	}: ThresholdFormProps = $props();

	// ── Helpers ──────────────────────────────────────────────────────────

	function handleNumberInput(
		e: Event,
		onChange: (value: number) => void,
	) {
		const input = e.target as HTMLInputElement;
		const val = input.value;
		if (val === "") {
			onChange(0);
		} else {
			const num = parseInt(val, 10);
			if (!isNaN(num) && num >= 0 && num <= 100) {
				onChange(num);
			}
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's threshold fields exactly.
  Same form layout with space-y-4, same FormLabel + Input + description pattern.
-->
<div class={cn("space-y-4", className)}>
	<!-- CPU Threshold -->
	<!--
	  Visual parity: matches Dokploy setup-monitoring.tsx lines 524-539.
	  Same FormLabel "CPU Threshold (%)", same NumberInput, same FormDescription.
	-->
	<div class="space-y-2">
		<div class="flex items-center gap-2">
			<Cpu class="size-4 text-muted-foreground" />
			<Label>CPU Threshold (%)</Label>
		</div>
		<Input
			type="number"
			placeholder="0"
			min="0"
			max="100"
			value={cpuThreshold}
			oninput={(e) => handleNumberInput(e, onCpuChange)}
		/>
		<p class="text-sm text-muted-foreground">
			Alert when CPU usage exceeds this percentage. Set to 0 to disable.
		</p>
	</div>

	<!-- Memory Threshold -->
	<!--
	  Visual parity: matches Dokploy setup-monitoring.tsx lines 541-556.
	  Same FormLabel "Memory Threshold (%)", same NumberInput, same FormDescription.
	-->
	<div class="space-y-2">
		<div class="flex items-center gap-2">
			<MemoryStick class="size-4 text-muted-foreground" />
			<Label>Memory Threshold (%)</Label>
		</div>
		<Input
			type="number"
			placeholder="0"
			min="0"
			max="100"
			value={memoryThreshold}
			oninput={(e) => handleNumberInput(e, onMemoryChange)}
		/>
		<p class="text-sm text-muted-foreground">
			Alert when memory usage exceeds this percentage. Set to 0 to disable.
		</p>
	</div>
</div>
