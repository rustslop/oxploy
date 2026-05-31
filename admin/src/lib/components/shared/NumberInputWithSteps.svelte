<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/number-input.tsx

  Numeric input with +/- step buttons and unit display.
  Visual parity: matches Dokploy's NumberInputWithSteps exactly — same flex layout,
  same button styling (h-9 w-9 outline icon), same centered input, same display text.

  Props:
    value        — current raw string value
    onChange     — callback with new raw string value
    placeholder  — input placeholder text
    step         — numeric step for +/- buttons
    converter    — UnitConverter for toValue/fromValue/formatDisplay
-->
<script lang="ts">
	import Minus from "@lucide/svelte/icons/minus";
	import Plus from "@lucide/svelte/icons/plus";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import type { UnitConverter } from "$lib/components/shared/number-input-utils.ts";

	// ── Types ────────────────────────────────────────────────────────────

	export interface NumberInputWithStepsProps {
		/** Current raw string value */
		value: string | undefined;
		/** Callback when value changes */
		onChange: (value: string) => void;
		/** Input placeholder text */
		placeholder: string;
		/** Numeric step for +/- buttons */
		step: number;
		/** Unit converter for value display and conversion */
		converter: UnitConverter;
	}

	let {
		value,
		onChange,
		placeholder,
		step,
		converter,
	}: NumberInputWithStepsProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	let numericValue = $derived(converter.toValue(value));
	let displayValue = $derived(converter.formatDisplay(numericValue));

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleIncrement() {
		onChange(converter.fromValue(numericValue + step));
	}

	function handleDecrement() {
		onChange(converter.fromValue(Math.max(0, numericValue - step)));
	}
</script>

<!--
  Visual parity: matches Dokploy's NumberInputWithSteps exactly.
  Flex column with gap-2: buttons row + display text.
  Button row: flex items-center gap-2 with h-9 w-9 outline icon buttons.
  Input: text-center between the two buttons.
  Display: text-xs text-muted-foreground text-center.
-->
<div class="flex flex-col gap-2">
	<div class="flex items-center gap-2">
		<Button
			type="button"
			variant="outline"
			size="icon"
			class="h-9 w-9 shrink-0"
			onclick={handleDecrement}
			disabled={numericValue <= 0}
		>
			<Minus class="h-4 w-4" />
		</Button>
		<Input
			{placeholder}
			value={value || ""}
			oninput={(e: Event) => {
				const target = e.target as HTMLInputElement;
				onChange(target.value);
			}}
			class="text-center"
		/>
		<Button
			type="button"
			variant="outline"
			size="icon"
			class="h-9 w-9 shrink-0"
			onclick={handleIncrement}
		>
			<Plus class="h-4 w-4" />
		</Button>
	</div>
	{#if displayValue}
		<span class="text-xs text-muted-foreground text-center">
			{displayValue}
		</span>
	{/if}
</div>
